//! The small window that asks for the label of a mark.

use super::gui::{
    app_icons, child, framed, instance, place, px, set_font, text_size, window_text, work_area,
    Font,
};
use super::hotkeys;
use super::util::wide;
use crate::lang::Lang;
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_BTNFACE;
use windows_sys::Win32::System::SystemServices::SS_NOPREFIX;
use windows_sys::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETCUEBANNER};
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const STYLE: u32 = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_TOPMOST | WS_EX_DLGMODALFRAME;
const LONGEST_LABEL: usize = 200;

thread_local! {
    /// The prompt of this thread and its edit, while it is open.
    static OPEN: Cell<Option<(HWND, HWND)>> = const { Cell::new(None) };
}

struct Prompt {
    window: HWND,
    question: HWND,
    edit: HWND,
    ok: HWND,
    cancel: HWND,
    font: RefCell<Font>,
    /// Save or cancel, once the user has decided.
    answer: Cell<Option<bool>>,
}

/// Asks for a label and waits for the answer; other windows of this thread
/// keep working meanwhile, `main` with its keyboard navigation. `None` means
/// cancelled. The caller notes the time of the mark before the call, because
/// typing takes a while.
pub fn ask_label(main: HWND, lang: Lang, time_text: &str, default_label: &str) -> Option<String> {
    if bring_to_front() {
        return None;
    }
    let previous = unsafe { GetForegroundWindow() };
    let title = format!("{} {time_text}", lang.pick("Mark at", "Мітка на"));
    let Some(prompt) = Prompt::create(lang, &title, default_label) else {
        // Better a mark without a proper name than a lost moment.
        return Some(default_label.to_string());
    };
    prompt.show(previous);
    let accepted = prompt.wait(main);
    let text = window_text(prompt.edit);
    prompt.close(previous);
    accepted.then(|| match text.trim() {
        "" => default_label.to_string(),
        t => t.to_string(),
    })
}

/// Shows the prompt of this thread again. `false` if there is none.
pub fn bring_to_front() -> bool {
    let Some((window, edit)) = OPEN.get() else {
        return false;
    };
    unsafe {
        SetForegroundWindow(window);
        SetFocus(edit);
    }
    true
}

/// Makes the open prompt of this thread save what has been typed so far.
/// `false` if there is none.
pub fn accept_open() -> bool {
    let Some((window, _)) = OPEN.get() else {
        return false;
    };
    unsafe { PostMessageW(window, WM_COMMAND, IDOK as WPARAM, 0) };
    true
}

/// What has been typed so far in the open prompt of this thread.
pub fn typed_so_far() -> Option<String> {
    let (_, edit) = OPEN.get()?;
    let text = window_text(edit).trim().to_string();
    (!text.is_empty()).then_some(text)
}

impl Prompt {
    fn create(lang: Lang, title: &str, default_label: &str) -> Option<Rc<Prompt>> {
        let class = w!("plux-bench-prompt");
        let title = wide(title);
        let window = unsafe {
            // Registering it again just fails, the class stays.
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_BTNFACE + 1) as usize as _,
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                EX_STYLE,
                class,
                title.as_ptr(),
                STYLE,
                0,
                0,
                0,
                0,
                // No owner: that would drag the main window to the front,
                // over the program that is being recorded, and hide the
                // prompt whenever the main window is minimized.
                null_mut(),
                null_mut(),
                instance(),
                null(),
            )
        };
        if window.is_null() {
            return None;
        }
        app_icons(window);
        let question = lang.pick("What is happening now?", "Що зараз відбувається?");
        let prompt = Rc::new(Prompt {
            window,
            question: child(window, w!("STATIC"), question, SS_NOPREFIX, 0),
            edit: framed(window, w!("EDIT"), ES_AUTOHSCROLL as u32, 0),
            ok: child(
                window,
                w!("BUTTON"),
                lang.pick("Save", "Зберегти"),
                WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                IDOK,
            ),
            cancel: child(
                window,
                w!("BUTTON"),
                lang.pick("Cancel", "Скасувати"),
                WS_TABSTOP,
                IDCANCEL,
            ),
            font: RefCell::new(Font::message(96, 100, false)),
            answer: Cell::new(None),
        });
        let hint = wide(default_label);
        unsafe {
            SendMessageW(prompt.edit, EM_LIMITTEXT, LONGEST_LABEL, 0);
            // 1: visible with the focus too, until something is typed.
            SendMessageW(prompt.edit, EM_SETCUEBANNER, 1, hint.as_ptr() as LPARAM);
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(&prompt) as isize);
        }
        OPEN.set(Some((window, prompt.edit)));
        Some(prompt)
    }

    /// In the middle of the monitor the user is looking at.
    fn show(&self, previous: HWND) {
        let area = work_area(previous);
        // The window takes the scale of the monitor once it is there.
        place(self.window, area.left, area.top, 0, 0);
        let (width, height) = self.arrange(unsafe { GetDpiForWindow(self.window) });
        place(
            self.window,
            (area.left + area.right - width) / 2,
            (area.top + area.bottom - height) / 2,
            width,
            height,
        );
        unsafe {
            ShowWindow(self.window, SW_SHOW);
            SetForegroundWindow(self.window);
            SetFocus(self.edit);
        }
    }

    /// Places the controls and returns the size of the whole window.
    fn arrange(&self, dpi: u32) -> (i32, i32) {
        let font = Font::message(dpi, 100, false);
        for control in [self.question, self.edit, self.ok, self.cancel] {
            set_font(control, &font);
        }
        let (margin, gap, width) = (px(14, dpi), px(8, dpi), px(400, dpi));
        let inner = width - 2 * margin;
        let line = text_size(self.window, &font, "Ag", inner).1;
        let button = [self.ok, self.cancel]
            .map(|b| text_size(self.window, &font, &window_text(b), inner).0)
            .into_iter()
            .fold(px(60, dpi), i32::max)
            + px(28, dpi);
        let (edit_height, button_height) = (line + px(10, dpi), line + px(12, dpi));

        let mut y = margin;
        place(self.question, margin, y, inner, line);
        y += line + gap;
        place(self.edit, margin, y, inner, edit_height);
        y += edit_height + 2 * gap;
        let right = width - margin - button;
        place(self.ok, right - gap - button, y, button, button_height);
        place(self.cancel, right, y, button, button_height);
        y += button_height + margin;

        // The controls have the new font by now, the old one may go.
        self.font.replace(font);
        let mut frame = RECT {
            right: width,
            bottom: y,
            ..Default::default()
        };
        unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, 0, EX_STYLE, dpi) };
        (frame.right - frame.left, frame.bottom - frame.top)
    }

    /// Runs the messages of this thread until the user decides.
    fn wait(&self, main: HWND) -> bool {
        let mut msg = MSG::default();
        loop {
            match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
                0 => {
                    // The thread is asked to end; its own loop must see that too.
                    unsafe { PostQuitMessage(msg.wParam as i32) };
                    return true;
                }
                1.. => {}
                _ => return true,
            }
            // One mark at a time: the key only brings the prompt back.
            if msg.message == WM_HOTKEY && msg.wParam == hotkeys::MARK.id as WPARAM {
                bring_to_front();
                continue;
            }
            unsafe {
                if IsDialogMessageW(self.window, &msg) == 0
                    && (main.is_null() || IsDialogMessageW(main, &msg) == 0)
                {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if let Some(answer) = self.answer.get() {
                return answer;
            }
        }
    }

    fn close(&self, previous: HWND) {
        OPEN.set(None);
        unsafe {
            // Not if the user has already gone to some other window, and
            // never the keyboard to a window that is minimized by now.
            if GetForegroundWindow() == self.window && IsIconic(previous) == 0 {
                SetForegroundWindow(previous);
            }
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // Set for as long as the `Prompt` lives; only shared access is ever made,
    // so nested calls of this function are fine.
    let prompt = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Prompt).as_ref();
    let Some(prompt) = prompt else {
        return DefWindowProcW(window, message, w, l);
    };
    match message {
        WM_COMMAND if (w & 0xFFFF) as i32 == IDOK => prompt.answer.set(Some(true)),
        WM_COMMAND if (w & 0xFFFF) as i32 == IDCANCEL => prompt.answer.set(Some(false)),
        WM_CLOSE => prompt.answer.set(Some(false)),
        WM_SETFOCUS => {
            SetFocus(prompt.edit);
        }
        WM_DPICHANGED if IsWindowVisible(window) != 0 => {
            let at = *(l as *const RECT);
            let (width, height) = prompt.arrange((w & 0xFFFF) as u32);
            place(window, at.left, at.top, width, height);
        }
        _ => return DefWindowProcW(window, message, w, l),
    }
    0
}
