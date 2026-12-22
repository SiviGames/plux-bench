//! Global hotkeys. `RegisterHotKey` makes Windows itself deliver exactly
//! these two combinations; no keyboard hook sees what the user types.

use super::console::{clock, default_label, stop_and_wait};
use super::gui::instance;
use super::prompt;
use crate::lang::Lang;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F10, VK_F9,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
    GetWindowLongPtrW, PostThreadMessageW, RegisterClassW, SetWindowLongPtrW, TranslateMessage,
    GWLP_USERDATA, MSG, WM_ENDSESSION, WM_HOTKEY, WM_QUIT, WNDCLASSW, WS_POPUP,
};

pub struct Hotkey {
    /// Comes back in `wParam` of `WM_HOTKEY`.
    pub id: i32,
    pub name: &'static str,
    key: u16,
}

pub const START_STOP: Hotkey = Hotkey {
    id: 1,
    name: "Ctrl+Shift+F9",
    key: VK_F9,
};
pub const MARK: Hotkey = Hotkey {
    id: 2,
    name: "Ctrl+Shift+F10",
    key: VK_F10,
};

pub const ALL: [Hotkey; 2] = [START_STOP, MARK];

impl Hotkey {
    /// `WM_HOTKEY` will come to the window. `false`: another program has the
    /// keys.
    pub fn register(&self, window: HWND) -> bool {
        let modifiers = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
        unsafe { RegisterHotKey(window, self.id, modifiers, self.key.into()) != 0 }
    }

    pub fn unregister(&self, window: HWND) {
        unsafe { UnregisterHotKey(window, self.id) };
    }

    pub fn unavailable(&self, lang: Lang) -> String {
        let why = lang.pick(
            "does not work: another program or another plux-bench window uses it",
            "не працює: ці клавіші зайняла інша програма або інше вікно plux-bench",
        );
        format!("{} {why}", self.name)
    }
}

/// The mark hotkey for the command line: a thread that waits for the keys and
/// asks for the label, while the main thread waits for the console. It also
/// saves the recording when Windows shuts down: a program that uses windows
/// is told about that by a message and not by a console event.
pub struct MarkKey {
    /// `false`: the keys are taken by another program.
    pub works: bool,
    thread_id: u32,
    done: Receiver<()>,
}

/// What the hidden window of that thread needs.
struct Listener {
    lang: Lang,
    origin: Instant,
    marks: Arc<AtomicUsize>,
    on_mark: Box<dyn Fn(f64, String)>,
    /// The mark whose label is being typed: its time and default label.
    pending: RefCell<Option<(f64, String)>>,
    done: Sender<()>,
}

impl MarkKey {
    /// `on_mark` gets the seconds between `origin` and the key press, and the
    /// label. `marks` is the number of marks so far, for the default label.
    pub fn listen(
        lang: Lang,
        origin: Instant,
        marks: Arc<AtomicUsize>,
        on_mark: impl Fn(f64, String) + Send + 'static,
    ) -> Option<MarkKey> {
        let (ready_tx, ready) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        std::thread::spawn(move || {
            let listener = Rc::new(Listener {
                lang,
                origin,
                marks,
                on_mark: Box::new(on_mark),
                pending: RefCell::default(),
                done: done_tx,
            });
            // Everything about a window happens on the thread that made it.
            let window = hidden_window(&listener);
            let works = MARK.register(window);
            let _ = ready_tx.send((works, unsafe { GetCurrentThreadId() }));
            listener.run();
            MARK.unregister(window);
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                DestroyWindow(window);
            }
            let _ = listener.done.send(());
        });
        let (works, thread_id) = ready.recv().ok()?;
        Some(MarkKey {
            works,
            thread_id,
            done,
        })
    }

    /// Stops listening. If a label is being typed, it is taken as it is.
    pub fn finish(self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        // Not longer: the console may be closing, and the report matters more.
        let _ = self.done.recv_timeout(Duration::from_secs(1));
    }
}

impl Listener {
    fn run(&self) {
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
            if msg.message == WM_HOTKEY {
                self.ask();
                continue;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn ask(&self) {
        let t = self.origin.elapsed().as_secs_f64();
        let default = default_label(self.marks.load(Ordering::Relaxed) + 1, self.lang);
        self.pending.replace(Some((t, default.clone())));
        let label = prompt::ask_label(null_mut(), self.lang, &clock(t), &default);
        let still_wanted = self.pending.take().is_some();
        if let (Some(label), true) = (label, still_wanted) {
            (self.on_mark)(t, label);
        }
    }

    /// Windows ends the process as soon as this returns.
    fn save_before_shutdown(&self) {
        // This thread is about to wait, so `finish` must not wait for it, and
        // the label has to be sent from here.
        if let Some((t, default)) = self.pending.take() {
            (self.on_mark)(t, prompt::typed_so_far().unwrap_or(default));
        }
        let _ = self.done.send(());
        stop_and_wait();
    }
}

/// Never shown, but not a "message-only" window either: those are not told
/// that Windows is shutting down.
fn hidden_window(listener: &Rc<Listener>) -> HWND {
    let class = w!("plux-bench-hidden");
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance(),
            lpszClassName: class,
            ..Default::default()
        });
        let window = CreateWindowExW(
            0,
            class,
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance(),
            null(),
        );
        // The thread keeps the listener until the window is gone.
        SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(listener) as isize);
        window
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let listener = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Listener).as_ref();
    match listener {
        Some(listener) if message == WM_ENDSESSION && w != 0 => {
            listener.save_before_shutdown();
            0
        }
        _ => DefWindowProcW(window, message, w, l),
    }
}
