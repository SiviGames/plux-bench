//! The window: choose the programs, start, put marks, stop, open the report.
//!
//! Plain Win32 controls. The recording itself runs on other threads; they
//! talk to the window through a channel and a posted message that says "look
//! into the channel", so nothing is lost or used after it is gone.

use super::collector::{running, WinSource};
use super::console::{clock, default_label, on_console_stop};
use super::{hotkeys, prompt, util};
use crate::cli::WindowArgs;
use crate::lang::Lang;
use crate::matcher::{normalize, AppSpec, Owner, ProcId, Tracker};
use crate::model::{Capabilities, Metric, Sample, Values, MAX_APPS};
use crate::recorder::{Config, Output, Recorder};
use crate::spi::RawProc;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use util::wide;
use windows_sys::core::PCWSTR;
use windows_sys::w;
use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemServices::{SS_ENDELLIPSIS, SS_NOPREFIX};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetFocus, GetKeyState, SetFocus, VK_LBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const NAME: PCWSTR = w!("plux-bench");
/// "Look into the channel."
const WM_EVENT: u32 = WM_APP + 1;
/// "Read the list of programs again."
const WM_REFRESH: u32 = WM_APP + 2;

const ID_SEARCH: i32 = 101;
const ID_REFRESH: i32 = 102;
const ID_PROGRAMS: i32 = 103;
const ID_OTHER: i32 = 104;
const ID_ELEVATE: i32 = 105;
const ID_START: i32 = 106;
const ID_MARK: i32 = 107;
const ID_OPEN_REPORT: i32 = 108;
const ID_OPEN_FOLDER: i32 = 109;

/// Client size at 100 % scale.
const SIZE: (i32, i32) = (760, 640);
const MIN_SIZE: (i32, i32) = (700, 500);

/// Opens the window and returns when it has been closed. A recording that is
/// still running then is saved first.
pub fn run(lang: Lang, args: WindowArgs) -> Result<(), String> {
    let out_dir = args.out_dir.unwrap_or_else(util::default_report_dir);
    let window = Window::create(lang, out_dir)?;
    window.preselect(&args.programs);
    window.refresh();
    window.show();

    let target = window.hwnd as isize;
    on_console_stop(move || unsafe {
        PostMessageW(target as HWND, WM_CLOSE, 0, 0);
    });

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
        unsafe {
            if IsDialogMessageW(window.hwnd, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        window.refresh_if_wanted();
    }
    Ok(())
}

/// For errors that happen without a window.
pub fn show_error(text: &str) {
    let style = MB_ICONERROR | MB_SETFOREGROUND;
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), NAME, style) };
}

// ---------------------------------------------------------------- state

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Idle,
    /// Opening the counters.
    Starting,
    Recording,
    /// Writing the report.
    Stopping,
}

/// What the other threads tell the window.
enum Event {
    Started(Result<Recorder, String>),
    Sample(Box<Sample>),
    Stopped(Result<Box<Output>, String>),
}

#[derive(Clone)]
struct Notifier {
    events: Sender<Event>,
    window: isize,
}

impl Notifier {
    fn send(&self, event: Event) {
        // The window lives until every recording thread has reported its
        // end, so the handle is always valid here.
        if self.events.send(event).is_ok() {
            unsafe { PostMessageW(self.window as HWND, WM_EVENT, 0, 0) };
        }
    }
}

/// Everything here is changed through `Cell` and `RefCell`: almost any call
/// into Windows may call the window procedure again, so there is never a
/// `&mut Window`, and no `RefCell` stays borrowed during such a call.
struct Window {
    hwnd: HWND,
    lang: Lang,
    out_dir: PathBuf,
    controls: Controls,
    fonts: RefCell<Rc<Fonts>>,
    mode: Cell<Mode>,
    notifier: Notifier,
    events: Receiver<Event>,

    /// The programs with a check mark, in the order they were chosen.
    chosen: RefCell<Vec<Program>>,
    /// The programs in the rows of the list.
    rows: RefCell<Vec<Program>>,
    /// The latest list of running programs.
    running: RefCell<Vec<Program>>,
    /// The list is being changed by the code, not by the user.
    filling: Cell<bool>,
    /// The list has to be read again as soon as no click is in progress.
    refresh_wanted: Cell<bool>,

    recorder: RefCell<Option<Recorder>>,
    labels: RefCell<Vec<String>>,
    latest: RefCell<Option<Sample>>,
    mark_count: Cell<usize>,
    /// The longest line in the list of marks.
    widest_mark: RefCell<String>,
    /// The mark whose label is being typed: its time and default label.
    pending_mark: RefCell<Option<(f64, String)>>,
    stop_after_prompt: Cell<bool>,
    report: RefCell<Option<PathBuf>>,

    /// Which of `hotkeys::ALL` work.
    registered: Cell<[bool; 2]>,
    /// The keys are left to the window that opens as administrator.
    restarting: Cell<bool>,
    /// Close as soon as the recording is saved.
    closing: Cell<bool>,
    message_open: Cell<bool>,
    last_focus: Cell<HWND>,
}

struct Controls {
    heading: HWND,
    search_label: HWND,
    search: HWND,
    refresh: HWND,
    programs: Table,
    other_label: HWND,
    other: HWND,
    selection: HWND,
    /// Text and button; absent with administrator rights.
    elevate: Option<(HWND, HWND)>,

    timer: HWND,
    live: Table,
    /// Why some numbers are missing; empty if none are.
    missing: HWND,
    marks_label: HWND,
    marks: HWND,

    start: HWND,
    mark: HWND,
    hotkeys: HWND,

    result: HWND,
    open_report: HWND,
    open_folder: HWND,
}

struct Fonts {
    normal: Font,
    bold: Font,
    big: Font,
}

impl Fonts {
    fn new(dpi: u32) -> Fonts {
        Fonts {
            normal: Font::message(dpi, 100, false),
            bold: Font::message(dpi, 115, true),
            big: Font::message(dpi, 260, false),
        }
    }
}

// ------------------------------------------------------------- creation

impl Window {
    fn create(lang: Lang, out_dir: PathBuf) -> Result<Rc<Window>, String> {
        let hwnd = unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
            });
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_BTNFACE + 1) as usize as _,
                lpszClassName: NAME,
                ..Default::default()
            });
            CreateWindowExW(
                0,
                NAME,
                NAME,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                0,
                CW_USEDEFAULT,
                0,
                null_mut(),
                null_mut(),
                instance(),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("CreateWindow: {}", std::io::Error::last_os_error()));
        }
        app_icons(hwnd);
        let (sender, events) = mpsc::channel();
        let controls = Controls::create(hwnd, lang);
        let window = Rc::new(Window {
            hwnd,
            lang,
            out_dir,
            last_focus: Cell::new(controls.search),
            controls,
            fonts: RefCell::new(Rc::new(Fonts::new(dpi_of(hwnd)))),
            mode: Cell::new(Mode::Idle),
            notifier: Notifier {
                events: sender,
                window: hwnd as isize,
            },
            events,
            chosen: RefCell::default(),
            rows: RefCell::default(),
            running: RefCell::default(),
            filling: Cell::new(false),
            refresh_wanted: Cell::new(false),
            recorder: RefCell::default(),
            labels: RefCell::default(),
            latest: RefCell::default(),
            mark_count: Cell::new(0),
            widest_mark: RefCell::default(),
            pending_mark: RefCell::default(),
            stop_after_prompt: Cell::new(false),
            report: RefCell::default(),
            registered: Cell::default(),
            restarting: Cell::new(false),
            closing: Cell::new(false),
            message_open: Cell::new(false),
        });
        // From here on messages reach the window object. `run` keeps it alive
        // until the window is gone, and WM_NCDESTROY clears the pointer.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&window) as isize) };
        let fonts = window.fonts.borrow().clone();
        window.controls.apply_fonts(&fonts);
        window.register_hotkeys();
        window.set_mode(Mode::Idle);
        Ok(window)
    }

    fn show(&self) {
        let dpi = dpi_of(self.hwnd);
        let area = work_area(self.hwnd);
        let mut at = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut at) };
        let width = px(SIZE.0, dpi).min(area.right - area.left);
        let height = px(SIZE.1, dpi).min(area.bottom - area.top);
        place(
            self.hwnd,
            at.left.clamp(area.left, area.right - width),
            at.top.clamp(area.top, area.bottom - height),
            width,
            height,
        );
        unsafe { ShowWindow(self.hwnd, SW_SHOWNORMAL) };
    }

    /// Tries the keys that do not work yet and says which of them do.
    fn register_hotkeys(&self) {
        let actions = [
            self.lang.pick("start or stop", "почати або зупинити"),
            self.lang.pick("put a mark", "поставити мітку"),
        ];
        let mut registered = self.registered.get();
        let mut lines = Vec::new();
        for ((key, action), works) in hotkeys::ALL.iter().zip(actions).zip(&mut registered) {
            *works = *works || key.register(self.hwnd);
            lines.push(if *works {
                format!("{} - {action}", key.name)
            } else {
                key.unavailable(self.lang)
            });
        }
        self.registered.set(registered);
        set_text(self.controls.hotkeys, &lines.join("\n"));
    }

    fn unregister_hotkeys(&self) {
        for key in &hotkeys::ALL {
            key.unregister(self.hwnd);
        }
        self.registered.set([false; 2]);
    }
}

impl Controls {
    /// The order is also the Tab order, and a text that stands before a
    /// field is what a screen reader calls the field.
    fn create(parent: HWND, lang: Lang) -> Controls {
        let text = |s: &str| child(parent, WC_STATICW, s, SS_NOPREFIX, 0);
        let line = |s: &str| child(parent, WC_STATICW, s, SS_NOPREFIX | SS_ENDELLIPSIS, 0);
        let edit = |id| framed(parent, WC_EDITW, ES_AUTOHSCROLL as u32, id);
        let button = |s: &str, id| child(parent, WC_BUTTONW, s, WS_TABSTOP, id);
        let controls = Controls {
            heading: text(lang.pick(
                "Tick the programs to measure",
                "Познач програми, які треба виміряти",
            )),
            search_label: text(lang.pick("Search:", "Пошук:")),
            search: edit(ID_SEARCH),
            refresh: button(lang.pick("Refresh", "Оновити"), ID_REFRESH),
            programs: Table::create(
                parent,
                ID_PROGRAMS,
                LVS_EX_CHECKBOXES,
                &program_columns(lang),
            ),
            other_label: text(lang.pick(
                "Other names, separated by commas (they need not be running yet):",
                "Інші назви через кому (можуть бути ще не запущені):",
            )),
            other: edit(ID_OTHER),
            selection: line(""),
            elevate: if util::is_elevated() {
                None
            } else {
                let note = text(lang.pick(
                    "Network per program needs administrator rights.",
                    "Мережу кожної програми видно лише з правами адміністратора.",
                ));
                let label = lang.pick("Restart as administrator", "Перезапустити як адміністратор");
                let again = button(label, ID_ELEVATE);
                unsafe { SendMessageW(again, BCM_SETSHIELD, 0, 1) };
                Some((note, again))
            },
            timer: text(""),
            live: Table::create(parent, 0, 0, &live_columns(lang)),
            missing: text(""),
            marks_label: text(lang.pick("Marks", "Мітки")),
            marks: framed(
                parent,
                WC_LISTBOXW,
                WS_VSCROLL | WS_HSCROLL | LBS_NOINTEGRALHEIGHT as u32,
                0,
            ),
            start: button("", ID_START),
            mark: button(lang.pick("Put a mark", "Поставити мітку"), ID_MARK),
            hotkeys: text(""),
            result: line(""),
            open_report: button(lang.pick("Open report", "Відкрити звіт"), ID_OPEN_REPORT),
            open_folder: button(lang.pick("Open folder", "Відкрити теку"), ID_OPEN_FOLDER),
        };
        let hint = wide(lang.pick("for example: game, disc*", "наприклад: game, disc*"));
        unsafe { SendMessageW(controls.other, EM_SETCUEBANNER, 1, hint.as_ptr() as LPARAM) };
        controls
    }

    /// Shown while nothing is being recorded.
    fn idle(&self) -> Vec<HWND> {
        let mut all = vec![
            self.heading,
            self.search_label,
            self.search,
            self.refresh,
            self.programs.hwnd,
            self.other_label,
            self.other,
            self.selection,
        ];
        if let Some((note, button)) = self.elevate {
            all.extend([note, button]);
        }
        all
    }

    fn recording(&self) -> [HWND; 5] {
        [
            self.timer,
            self.live.hwnd,
            self.missing,
            self.marks_label,
            self.marks,
        ]
    }

    /// Shown when there is a finished report.
    fn finished(&self) -> [HWND; 3] {
        [self.result, self.open_report, self.open_folder]
    }

    fn apply_fonts(&self, fonts: &Fonts) {
        let normal = [self.mark, self.hotkeys];
        for control in self
            .idle()
            .into_iter()
            .chain(self.recording())
            .chain(self.finished())
            .chain(normal)
        {
            set_font(control, &fonts.normal);
        }
        set_font(self.heading, &fonts.bold);
        set_font(self.start, &fonts.bold);
        set_font(self.timer, &fonts.big);
    }
}

// --------------------------------------------------------------- layout

impl Window {
    /// Places the controls. All sizes come from the measured texts, so that
    /// both languages, every scale and every system font fit.
    fn layout(&self) {
        let c = &self.controls;
        let dpi = dpi_of(self.hwnd);
        let client = client_rect(self.hwnd);
        if client.right == 0 || client.bottom == 0 {
            return;
        }
        let fonts = self.fonts.borrow().clone();
        let size = |font: &Font, text: &str, width: i32| text_size(self.hwnd, font, text, width);
        let button_width = |b: HWND| size(&fonts.normal, &window_text(b), i32::MAX).0 + px(28, dpi);
        let line = size(&fonts.normal, "Ag", i32::MAX).1;
        let (margin, gap) = (px(14, dpi), px(8, dpi));
        let (edit, button) = (line + px(10, dpi), line + px(12, dpi));
        // For a text next to something higher.
        let middle = |y: i32, height: i32, own: i32| y + (height - own) / 2;
        let (left, right) = (margin, client.right - margin);
        let width = right - left;
        let mut top = margin;
        let mut bottom = client.bottom - margin;
        let idle = matches!(self.mode.get(), Mode::Idle | Mode::Starting);

        if idle && self.report.borrow().is_some() {
            let (report, folder) = (button_width(c.open_report), button_width(c.open_folder));
            let y = bottom - button;
            place(c.open_folder, right - folder, y, folder, button);
            place(
                c.open_report,
                right - folder - gap - report,
                y,
                report,
                button,
            );
            let rest = width - folder - report - 2 * gap;
            place(c.result, left, middle(y, button, line), rest, line);
            bottom = y - gap;
        }

        // The width does not change between "start" and "stop".
        let start = [Mode::Idle, Mode::Starting, Mode::Recording, Mode::Stopping]
            .map(|m| size(&fonts.bold, start_text(m, self.lang), i32::MAX).0)
            .into_iter()
            .fold(0, i32::max)
            + px(40, dpi);
        let mark = button_width(c.mark);
        let keys_left = left + start + gap + mark + 2 * gap;
        let keys = size(
            &fonts.normal,
            &window_text(c.hotkeys),
            (right - keys_left).max(1),
        );
        let big = (line + px(28, dpi)).max(keys.1);
        let y = bottom - big;
        place(c.start, left, y, start, big);
        place(c.mark, left + start + gap, y, mark, big);
        place(
            c.hotkeys,
            keys_left,
            middle(y, big, keys.1),
            (right - keys_left).max(0),
            keys.1,
        );
        bottom = y - margin;

        if idle {
            if let Some((note, again)) = c.elevate {
                // Some room for the shield.
                let again_width = button_width(again) + px(20, dpi);
                let note_width = width - again_width - 2 * gap;
                let note_height = size(&fonts.normal, &window_text(note), note_width).1;
                let height = button.max(note_height);
                let y = bottom - height;
                place(
                    note,
                    left,
                    middle(y, height, note_height),
                    note_width,
                    note_height,
                );
                place(
                    again,
                    right - again_width,
                    middle(y, height, button),
                    again_width,
                    button,
                );
                bottom = y - gap;
            }
            place(c.selection, left, bottom - line, width, line);
            bottom -= line + gap;
            place(c.other, left, bottom - edit, width, edit);
            bottom -= edit + px(4, dpi);
            place(c.other_label, left, bottom - line, width, line);
            bottom -= line + gap;

            let heading = size(&fonts.bold, "Ag", i32::MAX).1;
            place(c.heading, left, top, width, heading);
            top += heading + gap;
            let label = size(&fonts.normal, &window_text(c.search_label), i32::MAX).0;
            let refresh = button_width(c.refresh);
            place(c.search_label, left, middle(top, button, line), label, line);
            place(
                c.search,
                left + label + gap,
                middle(top, button, edit),
                width - label - refresh - 2 * gap,
                edit,
            );
            place(c.refresh, right - refresh, top, refresh, button);
            top += button + gap;
            place(c.programs.hwnd, left, top, width, (bottom - top).max(0));
            self.fit_programs();
        } else {
            let timer = size(&fonts.big, "0", i32::MAX).1;
            place(c.timer, left, top, width, timer);
            top += timer + gap;
            let missing = window_text(c.missing);
            let missing_height = match missing.is_empty() {
                true => 0,
                false => size(&fonts.normal, &missing, width).1 + gap,
            };
            // The marks get at least a few lines.
            let room = bottom - top - missing_height - 5 * line;
            let columns = self.live_widths();
            let table = c.live.full_height(columns.iter().sum(), width);
            let table = table.clamp(0, room.max(0));
            place(c.live.hwnd, left, top, width, table);
            c.live.fit_columns(&columns);
            top += table + gap;
            place(c.missing, left, top, width, (missing_height - gap).max(0));
            top += missing_height;
            place(c.marks_label, left, top, width, line);
            top += line + px(4, dpi);
            place(c.marks, left, top, width, (bottom - top).max(0));
            self.fit_marks();
        }
        // Windows keeps the old pixels of a moved or resized text, also where
        // the text now breaks or ends differently.
        for text in [c.selection, c.hotkeys, c.missing, c.marks_label, c.result]
            .into_iter()
            .chain(c.elevate.map(|(note, _)| note))
        {
            unsafe { InvalidateRect(text, null(), 1) };
        }
    }

    /// The least width of every column of the live table.
    fn live_widths(&self) -> Vec<i32> {
        let mut texts = live_rows(&[], None, self.lang);
        texts.push(live_columns(self.lang).map(String::from).into());
        texts.push(widest_live_row(self.lang));
        self.column_widths(&texts)
    }

    /// Widths in which all these rows can be read.
    fn column_widths(&self, rows: &[Vec<String>]) -> Vec<i32> {
        let fonts = self.fonts.borrow().clone();
        // The table leaves some room on both sides of a text.
        let around = px(18, dpi_of(self.hwnd));
        let width = |text: &String| text_size(self.hwnd, &fonts.normal, text, i32::MAX).0 + around;
        (0..rows[0].len())
            .map(|column| rows.iter().map(|row| width(&row[column])).max().unwrap())
            .collect()
    }

    /// Lets the list of marks scroll as far as its longest line goes.
    fn fit_marks(&self) {
        let fonts = self.fonts.borrow().clone();
        let text = self.widest_mark.borrow().clone();
        let width = text_size(self.hwnd, &fonts.normal, &text, i32::MAX).0;
        let width = width + px(8, dpi_of(self.hwnd));
        let list = self.controls.marks;
        unsafe { SendMessageW(list, LB_SETHORIZONTALEXTENT, width as WPARAM, 0) };
    }

    fn change_dpi(&self, dpi: u32, suggested: RECT) {
        let fonts = Rc::new(Fonts::new(dpi));
        self.controls.apply_fonts(&fonts);
        // The controls no longer use the old ones, so they may go now.
        self.fonts.replace(fonts);
        place(
            self.hwnd,
            suggested.left,
            suggested.top,
            suggested.right - suggested.left,
            suggested.bottom - suggested.top,
        );
        self.layout();
    }

    fn set_mode(&self, mode: Mode) {
        self.mode.set(mode);
        let c = &self.controls;
        let idle = matches!(mode, Mode::Idle | Mode::Starting);
        let has_report = self.report.borrow().is_some();
        set_text(c.start, start_text(mode, self.lang));
        set_text(
            self.hwnd,
            match mode {
                Mode::Idle | Mode::Starting => "plux-bench",
                _ => self
                    .lang
                    .pick("Recording - plux-bench", "Йде запис - plux-bench"),
            },
        );
        self.layout();
        // Shown before the others are hidden, and enabled before the focus
        // moves: a hidden or disabled control must not keep the focus.
        let groups = [
            (c.idle(), idle),
            (c.recording().to_vec(), !idle),
            (c.finished().to_vec(), idle && has_report),
        ];
        for wanted in [true, false] {
            for (group, _) in groups.iter().filter(|(_, visible)| *visible == wanted) {
                for &control in group {
                    unsafe { ShowWindow(control, if wanted { SW_SHOWNA } else { SW_HIDE }) };
                }
            }
        }
        let start = matches!(mode, Mode::Idle | Mode::Recording);
        unsafe {
            EnableWindow(c.start, start.into());
            EnableWindow(c.mark, (mode == Mode::Recording).into());
        }
        match mode {
            Mode::Idle | Mode::Starting => self.focus(c.programs.hwnd),
            // So that a stray Enter puts a mark and does not stop.
            Mode::Recording => self.focus(c.mark),
            Mode::Stopping => self.focus(c.live.hwnd),
        }
    }

    /// `SetFocus` in a window that is in the background would take the
    /// keyboard away from the program the user is in.
    fn focus(&self, control: HWND) {
        self.last_focus.set(control);
        unsafe {
            if GetForegroundWindow() == self.hwnd {
                SetFocus(control);
            }
        }
    }

    fn tell(&self, icon: MESSAGEBOX_STYLE, text: &str) {
        self.message_open.set(true);
        let style = icon | MB_SETFOREGROUND;
        unsafe { MessageBoxW(self.hwnd, wide(text).as_ptr(), NAME, style) };
        self.message_open.set(false);
    }
}

fn start_text(mode: Mode, lang: Lang) -> &'static str {
    match mode {
        Mode::Idle => lang.pick("Start recording", "Почати запис"),
        Mode::Starting => lang.pick("Starting...", "Починаю..."),
        Mode::Recording => lang.pick("Stop", "Зупинити"),
        Mode::Stopping => lang.pick("Saving...", "Зберігаю звіт..."),
    }
}

// -------------------------------------------------- choosing the programs

/// Running processes with the same name.
#[derive(Clone, Debug, PartialEq)]
struct Program {
    /// Normalized name: `discord`
    key: String,
    /// `Discord.exe`
    name: String,
    processes: u32,
    memory: u64,
}

impl Program {
    /// `Discord`
    fn label(&self) -> &str {
        match self.name.to_lowercase().strip_suffix(".exe") {
            // ".exe" is four bytes in any letter case.
            Some(_) => &self.name[..self.name.len() - 4],
            None => &self.name,
        }
    }
}

/// Groups the processes by name, the largest memory first.
fn group_programs(processes: &[RawProc], own_pid: u32) -> Vec<Program> {
    let own = processes.iter().find(|p| p.pid == own_pid);
    let own = own.map(|p| normalize(&p.name));
    let mut programs: Vec<Program> = Vec::new();
    for p in processes {
        let key = normalize(&p.name);
        if p.pid <= 4 || key.is_empty() || Some(&key) == own.as_ref() {
            continue;
        }
        match programs.iter_mut().find(|x| x.key == key) {
            Some(x) => {
                x.processes += 1;
                x.memory += p.private_working_set;
            }
            None => programs.push(Program {
                key,
                name: p.name.clone(),
                processes: 1,
                memory: p.private_working_set,
            }),
        }
    }
    programs.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.key.cmp(&b.key)));
    programs
}

/// The rows of the list: the running programs, and the chosen ones that have
/// exited meanwhile, so that their check mark can still be removed.
fn visible_rows(running: &[Program], chosen: &[Program], search: &str) -> Vec<Program> {
    let search = search.trim().to_lowercase();
    let gone = chosen
        .iter()
        .filter(|c| !running.iter().any(|r| r.key == c.key))
        .map(|c| Program {
            processes: 0,
            memory: 0,
            ..c.clone()
        });
    running
        .iter()
        .cloned()
        .chain(gone)
        .filter(|p| p.name.to_lowercase().contains(&search))
        .collect()
}

/// Names separated by commas. The error is the name that makes no sense.
fn parse_names(text: &str) -> Result<Vec<AppSpec>, String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| AppSpec::parse(s).ok_or_else(|| s.to_string()))
        .collect()
}

/// What to record: the chosen programs, then the typed names.
fn selected_specs(chosen: &[Program], typed: &str) -> Result<Vec<AppSpec>, String> {
    let from_list = chosen.iter().map(|p| AppSpec {
        label: p.label().to_string(),
        patterns: vec![p.key.clone()],
    });
    let mut specs: Vec<AppSpec> = Vec::new();
    for spec in from_list.chain(parse_names(typed)?) {
        spec.add_to(&mut specs);
    }
    Ok(specs)
}

/// Whether something that is running now would be counted for this program.
fn is_running(spec: &AppSpec, running: &[Program]) -> bool {
    let processes: Vec<ProcId> = running
        .iter()
        .zip(1..)
        .map(|(p, pid)| ProcId {
            pid,
            parent: 0,
            created: 0,
            name: &p.name,
        })
        .collect();
    // The recording uses the same rules, so the answer is always the same.
    let owners = Tracker::new(vec![spec.clone()], 0).assign(&processes);
    owners.contains(&Owner::App(0))
}

fn not_running(lang: Lang) -> &'static str {
    lang.pick("not running", "не запущено")
}

/// What the selection is, with a hint at names that may be misspelled.
fn describe_selection(specs: &[AppSpec], running: &[Program], lang: Lang) -> String {
    if specs.is_empty() {
        return lang
            .pick("Nothing is selected yet", "Поки нічого не вибрано")
            .into();
    }
    let names: Vec<String> = specs
        .iter()
        .map(|s| match is_running(s, running) {
            true => s.label.clone(),
            false => format!("{} ({})", s.label, not_running(lang)),
        })
        .collect();
    format!("{}: {}", lang.pick("Selected", "Вибрано"), names.join(", "))
}

/// The arguments that open the window with the same selection.
///
/// The rights may come from another account, but the reports have to stay
/// with the user who asked for them.
fn restart_arguments(lang: Lang, out_dir: &Path, chosen: &[Program], typed: &str) -> String {
    // These characters would mean something else in a name.
    let from_list = chosen.iter().map(|p| p.label().replace([',', '='], "*"));
    let typed = typed.split(',').map(|s| s.trim().to_string());
    let out_dir = quote_argument(&out_dir.to_string_lossy());
    let mut line = format!("--lang {} window --out {out_dir} --", lang.code());
    for name in from_list.chain(typed).filter(|n| !n.is_empty()) {
        line.push(' ');
        line += &quote_argument(&name);
    }
    line
}

/// Quotes an argument the way every Windows program expects it: backslashes
/// are doubled only in front of a quotation mark.
fn quote_argument(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes + 1));
                backslashes = 0;
            }
            _ => backslashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', backslashes));
    out.push('"');
    out
}

impl Window {
    /// Ticks the running programs with these names; the others go to the
    /// field for programs that are not running yet.
    fn preselect(&self, names: &[String]) {
        self.read_running();
        let mut typed = Vec::new();
        for name in names {
            let key = normalize(name);
            let found = self.running.borrow().iter().find(|p| p.key == key).cloned();
            match found {
                Some(p) => self.chosen.borrow_mut().push(p),
                None => typed.push(name.as_str()),
            }
        }
        set_text(self.controls.other, &typed.join(", "));
    }

    fn read_running(&self) {
        // On an error the previous list stays: the names can still be typed.
        if let Ok(processes) = running() {
            let programs = group_programs(&processes, std::process::id());
            self.running.replace(programs);
        }
    }

    /// The rows are sorted by memory and may change places, so the list must
    /// not be read again between the press and the release of the button:
    /// the click would tick some other program.
    fn refresh_if_wanted(&self) {
        let pressed = unsafe { GetKeyState(VK_LBUTTON.into()) } < 0;
        if self.refresh_wanted.get() && !pressed {
            self.refresh_wanted.set(false);
            if self.mode.get() == Mode::Idle {
                self.refresh();
            }
        }
    }

    fn refresh(&self) {
        self.read_running();
        self.fill_programs();
        self.show_selection();
    }

    fn fill_programs(&self) {
        let table = &self.controls.programs;
        let search = window_text(self.controls.search);
        let rows = visible_rows(&self.running.borrow(), &self.chosen.borrow(), &search);
        let focused = table.focused();
        let focused_key = focused.and_then(|i| self.rows.borrow().get(i).map(|p| p.key.clone()));
        let cells = rows
            .iter()
            .map(|p| {
                let count = match p.processes {
                    0 => not_running(self.lang).into(),
                    n => n.to_string(),
                };
                let memory = (p.processes > 0).then_some(p.memory as f64);
                vec![p.name.clone(), count, megabytes(memory, self.lang)]
            })
            .collect();
        let checks: Vec<bool> = {
            let chosen = self.chosen.borrow();
            let is_chosen = |p: &Program| chosen.iter().any(|c| c.key == p.key);
            rows.iter().map(is_chosen).collect()
        };

        self.filling.set(true);
        table.set_rows(cells);
        for (row, &checked) in checks.iter().enumerate() {
            table.set_checked(row, checked);
        }
        // The rows are reused, so the focus has to follow its program.
        let now = focused_key.and_then(|key| rows.iter().position(|p| p.key == key));
        if now != focused {
            table.set_focused(now);
        }
        self.rows.replace(rows);
        self.filling.set(false);
        self.fit_programs();
    }

    fn fit_programs(&self) {
        let widest = [
            String::new(),
            not_running(self.lang).into(),
            megabytes(Some(WIDEST_MEMORY), self.lang),
        ];
        let header = program_columns(self.lang).map(String::from);
        let widths = self.column_widths(&[header.into(), widest.into()]);
        self.controls.programs.fit_columns(&widths);
    }

    fn show_selection(&self) {
        let typed = window_text(self.controls.other);
        let text = match selected_specs(&self.chosen.borrow(), &typed) {
            Ok(specs) => describe_selection(&specs, &self.running.borrow(), self.lang),
            Err(name) => bad_name(&name, self.lang),
        };
        set_text(self.controls.selection, &text);
    }

    /// The user has clicked a check box.
    fn on_check(&self, row: usize) {
        let Some(program) = self.rows.borrow().get(row).cloned() else {
            return;
        };
        let checked = self.controls.programs.is_checked(row);
        {
            let mut chosen = self.chosen.borrow_mut();
            chosen.retain(|p| p.key != program.key);
            if checked {
                chosen.push(program);
            }
        }
        self.show_selection();
    }

    /// What to record. Says what is wrong if that is not possible.
    fn valid_selection(&self) -> Option<Vec<AppSpec>> {
        let typed = window_text(self.controls.other);
        let specs = selected_specs(&self.chosen.borrow(), &typed);
        let problem = match specs {
            Ok(specs) if specs.len() <= MAX_APPS => return Some(specs),
            Ok(specs) => too_many(specs.len(), self.lang),
            Err(name) => bad_name(&name, self.lang),
        };
        self.tell(MB_ICONINFORMATION, &problem);
        None
    }

    fn elevate(&self) {
        // The new window would only refuse to open with a wrong selection.
        if self.valid_selection().is_none() {
            return;
        }
        let typed = window_text(self.controls.other);
        let arguments = restart_arguments(self.lang, &self.out_dir, &self.chosen.borrow(), &typed);
        // The new window needs the same keys as soon as it opens.
        self.restarting.set(true);
        self.unregister_hotkeys();
        if util::restart_elevated(&arguments) {
            self.close();
        } else {
            self.restarting.set(false);
            self.register_hotkeys();
            self.layout();
        }
    }
}

fn bad_name(name: &str, lang: Lang) -> String {
    format!(
        "{}: \"{name}\"",
        lang.pick("Not a program name", "Це не схоже на назву програми")
    )
}

fn too_many(n: usize, lang: Lang) -> String {
    match lang {
        Lang::En => format!("One recording takes at most {MAX_APPS} programs, not {n}."),
        Lang::Uk => format!("За раз можна виміряти не більше {MAX_APPS} програм, а вибрано {n}."),
    }
}

// ------------------------------------------------------------ recording

impl Window {
    fn toggle(&self) {
        match self.mode.get() {
            Mode::Idle => self.start(),
            Mode::Recording => self.stop(),
            // The previous press is still being carried out.
            Mode::Starting | Mode::Stopping => {}
        }
    }

    fn start(&self) {
        if self.message_open.get() || self.closing.get() {
            return;
        }
        let Some(specs) = self.valid_selection() else {
            return;
        };
        if specs.is_empty() {
            let text = self.lang.pick(
                "Tick a program in the list or type its name first.",
                "Спершу познач програму у списку або впиши її назву.",
            );
            return self.tell(MB_ICONINFORMATION, text);
        }

        self.labels
            .replace(specs.iter().map(|s| s.label.clone()).collect());
        self.latest.replace(None);
        self.mark_count.set(0);
        self.widest_mark.take();
        set_text(self.controls.missing, "");
        unsafe { SendMessageW(self.controls.marks, LB_RESETCONTENT, 0, 0) };
        self.show_live();
        self.set_mode(Mode::Starting);

        let config = Config {
            apps: specs,
            interval: Duration::from_secs(1),
            spare_dir: util::spare_report_dir(&self.out_dir),
            out_dir: self.out_dir.clone(),
            lang: self.lang,
            started: util::local_time(),
            own_pid: std::process::id(),
        };
        // Opening the counters can take a second, hence a thread of its own.
        let notifier = self.notifier.clone();
        let samples = notifier.clone();
        std::thread::spawn(move || {
            let started = Recorder::start(config, WinSource::open, move |live| {
                samples.send(Event::Sample(Box::new(live.sample.clone())));
            });
            notifier.send(Event::Started(started));
        });
    }

    fn on_started(&self, result: Result<Recorder, String>) {
        match result {
            Ok(recorder) => {
                let missing = not_measured(recorder.capabilities(), self.lang);
                set_text(self.controls.missing, &missing);
                self.recorder.replace(Some(recorder));
                self.set_mode(Mode::Recording);
                if self.closing.get() {
                    self.stop();
                } else if unsafe { GetForegroundWindow() } != self.hwnd {
                    // Started by the hotkey over a game: nothing is seen,
                    // and a second press "to be sure" would stop it.
                    signal(MB_OK);
                }
            }
            Err(e) => {
                self.set_mode(Mode::Idle);
                self.failed(
                    self.lang
                        .pick("The recording did not start.", "Запис не почався."),
                    &e,
                );
            }
        }
    }

    fn mark(&self) {
        if prompt::bring_to_front() {
            return;
        }
        let Some(t) = self.recorder.borrow().as_ref().map(Recorder::elapsed) else {
            // Only the hotkey gets here. Silence would look like a mark.
            return signal(MB_ICONERROR);
        };
        let default = default_label(self.mark_count.get() + 1, self.lang);
        self.pending_mark.replace(Some((t, default.clone())));
        // The window keeps working during this call and may ask to stop.
        let label = prompt::ask_label(self.hwnd, self.lang, &clock(t), &default);
        let still_wanted = self.pending_mark.take().is_some();
        if let (Some(label), true) = (label, still_wanted) {
            self.add_mark(t, &label);
        }
        if self.stop_after_prompt.take() {
            self.stop();
        }
    }

    fn add_mark(&self, t: f64, label: &str) {
        if let Some(recorder) = self.recorder.borrow().as_ref() {
            recorder.mark(t, label);
        }
        self.mark_count.set(self.mark_count.get() + 1);
        let text = format!("{}   {label}", clock(t));
        let line = wide(&text);
        let list = self.controls.marks;
        unsafe {
            let row = SendMessageW(list, LB_ADDSTRING, 0, line.as_ptr() as LPARAM);
            SendMessageW(list, LB_SETTOPINDEX, row as WPARAM, 0);
        }
        let fonts = self.fonts.borrow().clone();
        let width = |text: &str| text_size(self.hwnd, &fonts.normal, text, i32::MAX).0;
        let wider = width(&text) > width(&self.widest_mark.borrow());
        if wider {
            self.widest_mark.replace(text);
            self.fit_marks();
        }
    }

    fn stop(&self) {
        // The moment being described belongs to this recording: save its
        // label first, `mark` then comes back here.
        if prompt::accept_open() {
            self.stop_after_prompt.set(true);
            return;
        }
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        self.set_mode(Mode::Stopping);
        let notifier = self.notifier.clone();
        std::thread::spawn(move || {
            let result = recorder.stop().map(Box::new);
            if let Ok(out) = &result {
                open(&out.html);
            }
            notifier.send(Event::Stopped(result));
        });
    }

    fn on_stopped(&self, result: Result<Box<Output>, String>) {
        let result = result.map(|out| (out.html, out.warnings));
        if let Ok((html, _)) = &result {
            let name = html.file_name().unwrap_or_default().to_string_lossy();
            let saved = self.lang.pick("Report saved", "Звіт збережено");
            set_text(self.controls.result, &format!("{saved}: {name}"));
            self.report.replace(Some(html.clone()));
        }
        self.set_mode(Mode::Idle);
        match result {
            Err(e) => self.failed(
                self.lang
                    .pick("The report was not saved.", "Звіт не збережено."),
                &e,
            ),
            Ok((_, warnings)) if !warnings.is_empty() => self.failed(
                self.lang.pick(
                    "The report is saved, but not everything went well.",
                    "Звіт збережено, але не все пройшло гладко.",
                ),
                &warnings.join("\n"),
            ),
            Ok(_) if self.closing.get() => self.close(),
            Ok(_) => self.refresh(),
        }
    }

    /// Tells about a problem, then goes on with closing if that was the plan.
    fn failed(&self, what: &str, details: &str) {
        self.tell(MB_ICONWARNING, &format!("{what}\n\n{details}"));
        if self.closing.get() {
            self.close();
        }
    }

    fn on_event(&self, event: Event) {
        match event {
            Event::Started(result) => self.on_started(result),
            Event::Stopped(result) => self.on_stopped(result),
            Event::Sample(sample) => {
                self.latest.replace(Some(*sample));
                self.show_live();
            }
        }
    }

    fn close(&self) {
        self.closing.set(true);
        match self.mode.get() {
            Mode::Idle => {
                unsafe { DestroyWindow(self.hwnd) };
            }
            Mode::Recording => self.stop(),
            // Goes on in `on_started` or `on_stopped`.
            Mode::Starting | Mode::Stopping => {}
        }
    }

    /// Windows is shutting down and ends the process as soon as this returns,
    /// so here, and only here, the window waits for the report.
    fn save_before_shutdown(&self) {
        let deadline = Instant::now() + Duration::from_secs(4);
        while matches!(self.mode.get(), Mode::Starting | Mode::Stopping) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(left) {
                Ok(Event::Started(Ok(recorder))) => {
                    self.recorder.replace(Some(recorder));
                    self.mode.set(Mode::Recording);
                }
                Ok(Event::Started(Err(_)) | Event::Stopped(_)) => self.mode.set(Mode::Idle),
                Ok(Event::Sample(_)) => {}
                Err(_) => return,
            }
        }
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        if let Some((t, default)) = self.pending_mark.take() {
            recorder.mark(t, prompt::typed_so_far().unwrap_or(default));
        }
        // There is nobody left to show an error to.
        let _ = recorder.stop();
        self.mode.set(Mode::Idle);
    }

    fn show_live(&self) {
        // Nobody sees a minimized window; it catches up in WM_SIZE.
        if unsafe { IsIconic(self.hwnd) } != 0 {
            return;
        }
        let latest = self.latest.borrow().clone();
        let t = latest.as_ref().map_or(0.0, |s| s.t);
        set_text(self.controls.timer, &clock(t));
        let rows = live_rows(&self.labels.borrow(), latest.as_ref(), self.lang);
        self.controls.live.set_rows(rows);
    }
}

/// One of the sounds of Windows, for what happens while the window is not seen.
fn signal(kind: MESSAGEBOX_STYLE) {
    unsafe { MessageBeep(kind) };
}

/// Opens a file or folder; `ShellExecute` may need COM.
fn open(path: &Path) -> bool {
    let flags = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
    let com = unsafe { CoInitializeEx(null(), flags) } >= 0;
    let opened = util::open_path(path);
    if com {
        unsafe { CoUninitialize() };
    }
    opened
}

// ----------------------------------------------------- numbers as texts

/// Never a zero in place of a value that was not measured.
const NOT_MEASURED: &str = "\u{2014}";

fn percent(v: Option<f64>) -> String {
    match v {
        None => NOT_MEASURED.into(),
        Some(v) if v < 1.0 => format!("{v:.2}%"),
        Some(v) => format!("{v:.1}%"),
    }
}

fn megabytes(v: Option<f64>, lang: Lang) -> String {
    let Some(v) = v else {
        return NOT_MEASURED.into();
    };
    format!("{:.0} {}", v / 1048576.0, lang.pick("MB", "МБ"))
}

fn speed(v: Option<f64>, lang: Lang) -> String {
    match v {
        None => NOT_MEASURED.into(),
        Some(v) if v < 1048576.0 => {
            format!("{:.0} {}", v / 1024.0, lang.pick("KB/s", "КБ/с"))
        }
        Some(v) => format!("{:.1} {}", v / 1048576.0, lang.pick("MB/s", "МБ/с")),
    }
}

/// Half of a sum would look like a whole one, so both parts must be known.
fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    Some(a? + b?)
}

fn program_columns(lang: Lang) -> [&'static str; 3] {
    [
        lang.pick("Program", "Програма"),
        lang.pick("Processes", "Процесів"),
        lang.pick("Memory", "Пам'ять"),
    ]
}

/// The place of the last column of `live_columns`.
const PROCESSES_COLUMN: usize = 7;

fn live_columns(lang: Lang) -> [&'static str; 8] {
    [
        lang.pick("Program", "Програма"),
        "CPU",
        lang.pick("Memory", "Пам'ять"),
        "GPU",
        lang.pick("Video memory", "Відеопам'ять"),
        lang.pick("Disk", "Диск"),
        lang.pick("Network", "Мережа"),
        lang.pick("Processes", "Процесів"),
    ]
}

const WIDEST_MEMORY: f64 = 99999.0 * 1048576.0;

/// The columns are made for numbers up to these.
fn widest_live_row(lang: Lang) -> Vec<String> {
    const WIDEST_SPEED: f64 = 999.9 * 1048576.0;
    let row = Values::default()
        .with(Metric::Cpu, 100.0)
        .with(Metric::Mem, WIDEST_MEMORY)
        .with(Metric::Gpu, 100.0)
        .with(Metric::Vram, WIDEST_MEMORY)
        .with(Metric::DiskRead, WIDEST_SPEED)
        .with(Metric::DiskWrite, 0.0)
        .with(Metric::NetRecv, WIDEST_SPEED)
        .with(Metric::NetSend, 0.0);
    let mut cells = live_cells("", &row, lang);
    cells[PROCESSES_COLUMN] = not_running(lang).into();
    cells
}

/// Explains the dashes of the live table; empty if there is nothing to say.
fn not_measured(caps: Capabilities, lang: Lang) -> String {
    let mut why = Vec::new();
    if !caps.app_network {
        why.push(match caps.elevated {
            false => lang.pick(
                "network per program needs administrator rights",
                "мережа кожної програми потребує прав адміністратора",
            ),
            true => lang.pick(
                "Windows does not give the network per program",
                "Windows не дає мережу кожної програми",
            ),
        });
    }
    if !caps.gpu {
        why.push(lang.pick(
            "this computer has no GPU counters",
            "на цьому комп'ютері немає лічильників відеокарти",
        ));
    }
    if why.is_empty() {
        return String::new();
    }
    let means = lang.pick("means \"not measured\"", "означає \"не виміряно\"");
    format!("{NOT_MEASURED} {means}: {}.", why.join("; "))
}

fn live_cells(name: &str, v: &Values, lang: Lang) -> Vec<String> {
    let get = |m| v.get(m);
    vec![
        name.to_string(),
        percent(get(Metric::Cpu)),
        megabytes(get(Metric::Mem), lang),
        percent(get(Metric::Gpu)),
        megabytes(get(Metric::Vram), lang),
        speed(sum(get(Metric::DiskRead), get(Metric::DiskWrite)), lang),
        speed(sum(get(Metric::NetRecv), get(Metric::NetSend)), lang),
        get(Metric::Processes).map_or(NOT_MEASURED.into(), |n| format!("{n:.0}")),
    ]
}

/// Every program, then the whole system, then plux-bench itself.
fn live_rows(labels: &[String], sample: Option<&Sample>, lang: Lang) -> Vec<Vec<String>> {
    let nothing = Values::default();
    let mut rows: Vec<Vec<String>> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let values = sample.and_then(|s| s.apps.get(i)).unwrap_or(&nothing);
            let mut cells = live_cells(label, values, lang);
            if values.get(Metric::Processes) == Some(0.0) {
                cells[PROCESSES_COLUMN] = not_running(lang).into();
            }
            cells
        })
        .collect();
    rows.push(live_cells(
        lang.pick("Whole system", "Уся система"),
        sample.map_or(&nothing, |s| &s.system),
        lang,
    ));
    rows.push(live_cells(
        lang.pick("plux-bench itself", "Сам plux-bench"),
        sample.map_or(&nothing, |s| &s.own),
        lang,
    ));
    rows
}

// ------------------------------------------------------------- messages

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let window = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Window).as_ref();
    if let Some(answer) = window.and_then(|window| window.on_message(message, w, l)) {
        return answer;
    }
    DefWindowProcW(hwnd, message, w, l)
}

impl Window {
    /// `None` leaves the message to Windows.
    fn on_message(&self, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match message {
            WM_COMMAND => self.on_command((w & 0xFFFF) as i32, (w >> 16) as u32),
            WM_NOTIFY => {
                // Every notification starts with this header, and Windows
                // keeps it alive during the call.
                let header = l as *const NMHDR;
                if unsafe { (*header).hwndFrom } != self.controls.programs.hwnd {
                    return None;
                }
                unsafe { self.on_list(header) };
                return None;
            }
            WM_HOTKEY if w as i32 == hotkeys::START_STOP.id => self.toggle(),
            WM_HOTKEY if w as i32 == hotkeys::MARK.id => self.mark(),
            WM_EVENT => {
                while let Ok(event) = self.events.try_recv() {
                    self.on_event(event);
                }
            }
            // Carried out by `refresh_if_wanted`.
            WM_REFRESH => self.refresh_wanted.set(true),
            WM_SIZE if w as u32 != SIZE_MINIMIZED => {
                // The rows come first: the layout depends on their number.
                self.show_live();
                self.layout();
            }
            WM_GETMINMAXINFO => {
                // A large scale must not push the buttons off a small screen.
                let (dpi, area) = (dpi_of(self.hwnd), work_area(self.hwnd));
                let least = POINT {
                    x: px(MIN_SIZE.0, dpi).min(area.right - area.left),
                    y: px(MIN_SIZE.1, dpi).min(area.bottom - area.top),
                };
                unsafe { (*(l as *mut MINMAXINFO)).ptMinTrackSize = least };
            }
            WM_DPICHANGED => {
                let suggested = unsafe { *(l as *const RECT) };
                self.change_dpi((w & 0xFFFF) as u32, suggested);
            }
            WM_ACTIVATE => {
                if (w & 0xFFFF) as u32 == WA_INACTIVE {
                    let focus = unsafe { GetFocus() };
                    if unsafe { IsChild(self.hwnd, focus) } != 0 {
                        self.last_focus.set(focus);
                    }
                } else {
                    unsafe { PostMessageW(self.hwnd, WM_REFRESH, 0, 0) };
                    // The other program may have released the keys by now.
                    if self.registered.get() != [true; 2] && !self.restarting.get() {
                        self.register_hotkeys();
                        self.layout();
                    }
                }
                return None;
            }
            WM_SETFOCUS => {
                unsafe { SetFocus(self.last_focus.get()) };
            }
            // Enter presses the button that has the focus and nothing else.
            DM_GETDEFID => {
                let focus = unsafe { GetFocus() };
                let id = unsafe { GetDlgCtrlID(focus) };
                if !(ID_REFRESH..=ID_OPEN_FOLDER).contains(&id)
                    || [ID_PROGRAMS, ID_OTHER].contains(&id)
                {
                    return None;
                }
                return Some((DC_HASDEFID << 16) as LRESULT | id as LRESULT);
            }
            WM_CLOSE => self.close(),
            WM_QUERYENDSESSION => return Some(1),
            WM_ENDSESSION => {
                if w != 0 {
                    self.save_before_shutdown();
                }
            }
            WM_DESTROY => {
                self.unregister_hotkeys();
                unsafe { PostQuitMessage(0) };
            }
            WM_NCDESTROY => {
                unsafe { SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0) };
                return None;
            }
            _ => return None,
        }
        Some(0)
    }

    fn on_command(&self, id: i32, code: u32) {
        match (id, code) {
            (ID_SEARCH, EN_CHANGE) => self.fill_programs(),
            (ID_OTHER, EN_CHANGE) => self.show_selection(),
            (ID_REFRESH, BN_CLICKED) => self.refresh(),
            (ID_ELEVATE, BN_CLICKED) => self.elevate(),
            (ID_START, BN_CLICKED) => self.toggle(),
            (ID_MARK, BN_CLICKED) => self.mark(),
            (ID_OPEN_REPORT, BN_CLICKED) => self.open_result(|report| Some(report)),
            (ID_OPEN_FOLDER, BN_CLICKED) => self.open_result(Path::parent),
            _ => {}
        }
    }

    fn open_result(&self, which: impl Fn(&Path) -> Option<&Path>) {
        let report = self.report.borrow().clone();
        let Some(path) = report.as_deref().and_then(which) else {
            return;
        };
        if !open(path) {
            let text = self.lang.pick("Could not open:", "Не вдалося відкрити:");
            self.tell(MB_ICONWARNING, &format!("{text}\n{}", path.display()));
        }
    }

    /// # Safety
    /// `header` must point to a notification of the list of programs.
    unsafe fn on_list(&self, header: *const NMHDR) {
        match (*header).code {
            LVN_ITEMCHANGED if !self.filling.get() => {
                let change = &*header.cast::<NMLISTVIEW>();
                let check_box = (change.uOldState ^ change.uNewState) & LVIS_STATEIMAGEMASK != 0;
                if check_box && change.iItem >= 0 {
                    self.on_check(change.iItem as usize);
                }
            }
            // A click anywhere in the row counts, not only the small box.
            NM_CLICK => {
                let click = &*header.cast::<NMITEMACTIVATE>();
                let table = &self.controls.programs;
                if click.iItem >= 0 {
                    let row = click.iItem as usize;
                    // Left of the name is the box, which Windows handles.
                    if click.ptAction.x >= table.name_left(row) {
                        table.set_checked(row, !table.is_checked(row));
                    }
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- table

/// A report-style list that changes only the cells whose text has changed,
/// so that it does not flicker and keeps its scroll position.
struct Table {
    hwnd: HWND,
    cells: RefCell<Vec<Vec<String>>>,
}

impl Table {
    /// The first column is for names, the others for numbers.
    fn create(parent: HWND, id: i32, extra: u32, columns: &[&str]) -> Table {
        let style = LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS | LVS_NOSORTHEADER;
        let hwnd = framed(parent, WC_LISTVIEWW, style, id);
        // LABELTIP: a name that is cut off shows in full under the mouse.
        let extended = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP | extra;
        unsafe {
            SetWindowTheme(hwnd, w!("Explorer"), null());
            SendMessageW(hwnd, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, extended as LPARAM);
        }
        for (i, name) in columns.iter().enumerate() {
            let mut text = wide(name);
            let column = LVCOLUMNW {
                mask: LVCF_FMT | LVCF_TEXT | LVCF_WIDTH,
                fmt: if i == 0 { LVCFMT_LEFT } else { LVCFMT_RIGHT },
                cx: 50,
                pszText: text.as_mut_ptr(),
                ..Default::default()
            };
            let column = &raw const column as LPARAM;
            unsafe { SendMessageW(hwnd, LVM_INSERTCOLUMNW, i, column) };
        }
        Table {
            hwnd,
            cells: RefCell::default(),
        }
    }

    fn set_rows(&self, rows: Vec<Vec<String>>) {
        let old = self.cells.take();
        // Otherwise the scroll bars flicker with every row that comes or goes.
        // Not for a hidden list: turning the painting on again would show it.
        let paint_once = rows.len() != old.len() && unsafe { IsWindowVisible(self.hwnd) } != 0;
        if paint_once {
            unsafe { SendMessageW(self.hwnd, WM_SETREDRAW, 0, 0) };
        }
        for (i, row) in rows.iter().enumerate() {
            if i >= old.len() {
                let item = LVITEMW {
                    iItem: i as i32,
                    ..Default::default()
                };
                let item = &raw const item as LPARAM;
                unsafe { SendMessageW(self.hwnd, LVM_INSERTITEMW, 0, item) };
            }
            for (column, text) in row.iter().enumerate() {
                if old.get(i).and_then(|r| r.get(column)) != Some(text) {
                    self.set_cell(i, column, text);
                }
            }
        }
        for i in (rows.len()..old.len()).rev() {
            unsafe { SendMessageW(self.hwnd, LVM_DELETEITEM, i, 0) };
        }
        if paint_once {
            unsafe {
                SendMessageW(self.hwnd, WM_SETREDRAW, 1, 0);
                InvalidateRect(self.hwnd, null(), 1);
            }
        }
        self.cells.replace(rows);
    }

    fn set_cell(&self, row: usize, column: usize, text: &str) {
        let mut text = wide(text);
        let item = LVITEMW {
            iSubItem: column as i32,
            pszText: text.as_mut_ptr(),
            ..Default::default()
        };
        let item = &raw const item as LPARAM;
        unsafe { SendMessageW(self.hwnd, LVM_SETITEMTEXTW, row, item) };
    }

    fn state(&self, row: usize, mask: u32) -> u32 {
        unsafe { SendMessageW(self.hwnd, LVM_GETITEMSTATE, row, mask as LPARAM) as u32 }
    }

    fn set_state(&self, row: usize, mask: u32, state: u32) {
        let item = LVITEMW {
            stateMask: mask,
            state,
            ..Default::default()
        };
        let item = &raw const item as LPARAM;
        unsafe { SendMessageW(self.hwnd, LVM_SETITEMSTATE, row, item) };
    }

    /// State image 1 is the empty box, 2 the ticked one.
    fn is_checked(&self, row: usize) -> bool {
        self.state(row, LVIS_STATEIMAGEMASK) >> 12 == 2
    }

    fn set_checked(&self, row: usize, checked: bool) {
        if self.is_checked(row) != checked {
            self.set_state(row, LVIS_STATEIMAGEMASK, (1 + u32::from(checked)) << 12);
        }
    }

    fn focused(&self) -> Option<usize> {
        let flags = LVNI_FOCUSED as LPARAM;
        let row = unsafe { SendMessageW(self.hwnd, LVM_GETNEXTITEM, usize::MAX, flags) };
        usize::try_from(row).ok()
    }

    fn set_focused(&self, row: Option<usize>) {
        let both = LVIS_FOCUSED | LVIS_SELECTED;
        match row {
            Some(row) => self.set_state(row, both, both),
            None => {
                // All rows at once.
                self.set_state(usize::MAX, both, 0);
            }
        }
    }

    /// Where the name starts, right of the check box.
    fn name_left(&self, row: usize) -> i32 {
        let mut r = RECT {
            left: LVIR_LABEL as i32,
            ..Default::default()
        };
        let rect = &raw mut r as LPARAM;
        unsafe { SendMessageW(self.hwnd, LVM_GETITEMRECT, row, rect) };
        r.left
    }

    /// Gives the columns these widths, and all that is left to the names.
    fn fit_columns(&self, least: &[i32]) {
        let left = client_rect(self.hwnd).right - least.iter().sum::<i32>();
        for (i, &width) in least.iter().enumerate() {
            let width = if i == 0 { width + left.max(0) } else { width };
            unsafe {
                if SendMessageW(self.hwnd, LVM_GETCOLUMNWIDTH, i, 0) != width as LRESULT {
                    SendMessageW(self.hwnd, LVM_SETCOLUMNWIDTH, i, width as LPARAM);
                }
            }
        }
    }

    /// The height that shows every row, if the table gets `width` and its
    /// columns need `columns`.
    fn full_height(&self, columns: i32, width: i32) -> i32 {
        let mut header = RECT::default();
        // `left` says which part: 0 is the whole row.
        let mut row = RECT::default();
        unsafe {
            let bar = SendMessageW(self.hwnd, LVM_GETHEADER, 0, 0) as HWND;
            GetWindowRect(bar, &mut header);
            SendMessageW(self.hwnd, LVM_GETITEMRECT, 0, &raw mut row as LPARAM);
        }
        let rows = self.cells.borrow().len() as i32;
        let frame = 2 * unsafe { GetSystemMetrics(SM_CYEDGE) } + 2;
        let scroll_bar = match columns > width - frame {
            true => unsafe { GetSystemMetricsForDpi(SM_CYHSCROLL, dpi_of(self.hwnd)) },
            false => 0,
        };
        header.bottom - header.top + rows * (row.bottom - row.top) + frame + scroll_bar
    }
}

// ----------------------------------------------- helpers, also for prompt

pub(super) struct Font(HFONT);

impl Font {
    /// The font Windows uses for messages (Segoe UI unless changed).
    pub fn message(dpi: u32, percent: i32, bold: bool) -> Font {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        unsafe {
            SystemParametersInfoForDpi(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                (&raw mut metrics).cast(),
                0,
                dpi,
            );
            let mut font = metrics.lfMessageFont;
            font.lfHeight = font.lfHeight * percent / 100;
            if bold {
                font.lfWeight = FW_SEMIBOLD as i32;
            }
            Font(CreateFontIndirectW(&font))
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

/// Scales a length given for 96 dpi.
pub(super) fn px(length: i32, dpi: u32) -> i32 {
    length * dpi as i32 / 96
}

fn dpi_of(window: HWND) -> u32 {
    match unsafe { GetDpiForWindow(window) } {
        0 => 96,
        dpi => dpi,
    }
}

pub(super) fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(null()) }
}

/// Creates a visible control.
pub(super) fn child(parent: HWND, class: PCWSTR, text: &str, style: u32, id: i32) -> HWND {
    create_child(parent, class, text, style, 0, id)
}

/// A control with a sunken frame: a field or a list.
pub(super) fn framed(parent: HWND, class: PCWSTR, style: u32, id: i32) -> HWND {
    create_child(parent, class, "", style | WS_TABSTOP, WS_EX_CLIENTEDGE, id)
}

fn create_child(
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: u32,
    extended: u32,
    id: i32,
) -> HWND {
    let text = wide(text);
    let style = WS_CHILD | WS_VISIBLE | style;
    let id = id as usize as HMENU;
    unsafe {
        CreateWindowExW(
            extended,
            class,
            text.as_ptr(),
            style,
            0,
            0,
            0,
            0,
            parent,
            id,
            instance(),
            null(),
        )
    }
}

pub(super) fn window_text(window: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(window) as usize + 1];
        let len = GetWindowTextW(window, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }
}

/// Does nothing if the text is already there: setting it always repaints.
fn set_text(window: HWND, text: &str) {
    if window_text(window) != text {
        unsafe { SetWindowTextW(window, wide(text).as_ptr()) };
    }
}

/// The control only refers to the font, which has to outlive the use.
pub(super) fn set_font(control: HWND, font: &Font) {
    unsafe { SendMessageW(control, WM_SETFONT, font.0 as WPARAM, 1) };
}

/// Size of a text that may be broken into lines of at most `width`.
pub(super) fn text_size(window: HWND, font: &Font, text: &str, width: i32) -> (i32, i32) {
    let text = wide(text);
    let mut size = RECT {
        right: width,
        ..Default::default()
    };
    let flags = DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX;
    unsafe {
        let dc = GetDC(window);
        let previous = SelectObject(dc, font.0);
        DrawTextW(dc, text.as_ptr(), -1, &mut size, flags);
        SelectObject(dc, previous);
        ReleaseDC(window, dc);
    }
    (size.right, size.bottom)
}

pub(super) fn place(window: HWND, x: i32, y: i32, width: i32, height: i32) {
    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
    unsafe { SetWindowPos(window, null_mut(), x, y, width, height, flags) };
}

/// The monitor of the window without the taskbar.
pub(super) fn work_area(window: HWND) -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info);
    }
    info.rcWork
}

fn client_rect(window: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetClientRect(window, &mut r) };
    r
}

/// Gives the window the icon of the .exe.
pub(super) fn app_icons(window: HWND) {
    const ICON_RESOURCE: usize = 1;
    let dpi = dpi_of(window);
    for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
        unsafe {
            let size = GetSystemMetricsForDpi(metric, dpi);
            let name = ICON_RESOURCE as PCWSTR;
            // Shared icons are cached by Windows and must not be destroyed.
            let icon = LoadImageW(instance(), name, IMAGE_ICON, size, size, LR_SHARED);
            SendMessageW(window, WM_SETICON, kind as WPARAM, icon as LPARAM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CpuSource, DiskSource};

    fn process(pid: u32, name: &str, memory: u64) -> RawProc {
        RawProc {
            pid,
            name: name.into(),
            private_working_set: memory,
            ..Default::default()
        }
    }

    fn program(name: &str) -> Program {
        Program {
            key: normalize(name),
            name: name.into(),
            processes: 1,
            memory: 1,
        }
    }

    fn labels(specs: &[AppSpec]) -> Vec<&str> {
        specs.iter().map(|s| s.label.as_str()).collect()
    }

    #[test]
    fn processes_are_grouped_by_name() {
        let programs = group_programs(
            &[
                process(0, "", 9),
                process(4, "System", 9),
                process(10, "Chat.exe", 5),
                process(11, "chat.EXE", 6),
                process(12, "game.exe", 100),
                process(13, "plux-bench.exe", 1000),
                process(14, "plux-bench.exe", 1000),
            ],
            13,
        );
        let short: Vec<_> = programs
            .iter()
            .map(|p| (p.name.as_str(), p.processes, p.memory))
            .collect();
        assert_eq!(short, [("game.exe", 1, 100), ("Chat.exe", 2, 11)]);
    }

    #[test]
    fn search_hides_rows_and_exited_choices_stay() {
        let running = [program("Chat.exe"), program("game.exe")];
        let chosen = [program("game.exe"), program("old.exe")];
        let names = |search: &str| -> Vec<(String, u32)> {
            visible_rows(&running, &chosen, search)
                .into_iter()
                .map(|p| (p.name, p.processes))
                .collect()
        };
        assert_eq!(names("").len(), 3);
        assert_eq!(names(" CHAT "), [("Chat.exe".into(), 1)]);
        assert_eq!(names("old"), [("old.exe".into(), 0)]);
        assert!(names("nothing").is_empty());
    }

    #[test]
    fn typed_names() {
        let specs = parse_names(" discord, , Game = disc*,").unwrap();
        assert_eq!(labels(&specs), ["discord", "Game"]);
        assert_eq!(specs[1].patterns, ["disc*"]);
        assert!(parse_names(" , ").unwrap().is_empty());
        assert_eq!(parse_names("a, *").unwrap_err(), "*");
    }

    #[test]
    fn selection_has_no_duplicates() {
        let chosen = [program("Game.exe"), program("chat.exe")];
        let specs = selected_specs(&chosen, "game-server, CHAT.exe, other").unwrap();
        assert_eq!(labels(&specs), ["Game", "chat", "game-server", "other"]);
        assert!(selected_specs(&[], "").unwrap().is_empty());
    }

    #[test]
    fn selection_says_what_is_not_running() {
        let running = [program("Chat.exe"), program("game-server.exe")];
        let specs = parse_names("chat, chta, Play=game, *.x").unwrap();
        assert_eq!(
            describe_selection(&specs, &running, Lang::En),
            "Selected: chat, chta (not running), Play, *.x (not running)"
        );
        let nothing = describe_selection(&[], &running, Lang::Uk);
        assert_eq!(nothing, "Поки нічого не вибрано");
    }

    #[test]
    fn dashes_are_explained() {
        let mut caps = Capabilities {
            elevated: true,
            cpu: CpuSource::Cycles,
            disk: DiskSource::Physical,
            app_network: true,
            network_gaps: false,
            gpu: true,
        };
        assert_eq!(not_measured(caps, Lang::En), "");
        caps.gpu = false;
        assert!(!not_measured(caps, Lang::En).contains("network"));
        caps.app_network = false;
        assert!(!not_measured(caps, Lang::En).contains("administrator"));
        caps.elevated = false;
        let all = not_measured(caps, Lang::En);
        assert!(all.contains("administrator") && all.contains("GPU"));
    }

    #[test]
    fn arguments_are_quoted() {
        for (plain, quoted) in [
            ("a", r#""a""#),
            ("a b", r#""a b""#),
            (r"a\b", r#""a\b""#),
            (r"a\", r#""a\\""#),
            (r#"a"b"#, r#""a\"b""#),
            (r#"a\"b"#, r#""a\\\"b""#),
        ] {
            assert_eq!(quote_argument(plain), quoted);
        }
    }

    #[test]
    fn restart_keeps_the_selection() {
        let chosen = [program("My Chat.exe"), program("-a,b=c.exe")];
        assert_eq!(
            restart_arguments(Lang::Uk, Path::new(r"D:\My x"), &chosen, "disc*, , -x"),
            r#"--lang uk window --out "D:\My x" -- "My Chat" "-a*b*c" "disc*" "-x""#
        );
    }

    #[test]
    fn labels_drop_the_extension() {
        assert_eq!(program("Чат.EXE").label(), "Чат");
        assert_eq!(program("Registry").label(), "Registry");
    }

    #[test]
    fn numbers_as_texts() {
        assert_eq!(percent(Some(0.034)), "0.03%");
        assert_eq!(percent(Some(12.34)), "12.3%");
        assert_eq!(megabytes(Some(1048576.0 * 1500.4), Lang::En), "1500 MB");
        assert_eq!(speed(Some(2048.0), Lang::Uk), "2 КБ/с");
        assert_eq!(speed(Some(1048576.0 * 2.5), Lang::En), "2.5 MB/s");
        assert_eq!(sum(Some(1.0), Some(2.0)), Some(3.0));
        assert_eq!(sum(Some(1.0), None), None);
    }

    #[test]
    fn not_measured_is_never_a_zero() {
        let sample = Sample {
            apps: vec![Values::default().with(Metric::Cpu, 0.0)],
            ..Default::default()
        };
        let rows = live_rows(&["a".into()], Some(&sample), Lang::En);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][..3], ["a", "0.00%", NOT_MEASURED]);
        assert!(rows[1][1..].iter().all(|c| c == NOT_MEASURED));
        assert_eq!(live_rows(&[], None, Lang::En).len(), 2);
    }

    #[test]
    fn live_table_says_what_is_not_running() {
        let sample = Sample {
            apps: vec![Values::default().with(Metric::Processes, 0.0)],
            ..Default::default()
        };
        let rows = live_rows(&["a".into(), "b".into()], Some(&sample), Lang::En);
        assert_eq!(rows[0][PROCESSES_COLUMN], "not running");
        // Before the first sample nothing is known.
        assert_eq!(rows[1][PROCESSES_COLUMN], NOT_MEASURED);
    }
}
