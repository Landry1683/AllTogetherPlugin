//! Per-editor keyboard shortcut capture for Undo / Redo.
//!
//! REAPER handles its global shortcuts (Ctrl+Z = REAPER undo, Ctrl+Shift+Z = REAPER redo)
//! before forwarding keys to a hosted plugin window, so the egui key events never receive
//! those combinations while the plugin editor is focused. While the editor window is open we
//! install a low-level keyboard hook (`WH_KEYBOARD_LL`) on a dedicated thread with its own
//! message loop. Windows calls the most recently installed low-level hook first, so our hook
//! sees the key before REAPER's hook. It only swallows Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y when the
//! plugin's own child window (the baseview window hosting egui) has keyboard focus, and turns
//! them into lock-free requests polled by the egui update loop. The hook is removed when the
//! editor closes. Nothing here touches the audio thread.

#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Editing key captured by the keyboard hook while a text field of the plugin UI has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputKey {
    Backspace,
    Delete,
    Enter,
    Escape,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    A,
    Z,
    Y,
}

/// Event produced by the low-level keyboard hook for a focused text field and injected into egui.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextInputEvent {
    /// Characters to insert at the current cursor position.
    Text(String),
    /// Editing/navigation key with modifier state.
    Key {
        key: TextInputKey,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
}

/// Bridge between the low-level keyboard hook thread and the egui UI thread for text input.
///
/// REAPER intercepts most keyboard input (including printable keys) for its own global actions
/// before the hosted plugin window receives it, so typing in the patch title or preset name field
/// needs the same treatment as Ctrl+Z / Ctrl+Y: the low-level hook translates the key into a text
/// event and feeds it to egui. This bridge is only ever touched by the hook thread and the UI
/// thread, never by the audio thread.
#[derive(Default)]
pub struct TextInputBridge {
    active: AtomicBool,
    events: Mutex<Vec<TextInputEvent>>,
}

impl TextInputBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Called from the UI thread to tell the hook whether an egui text field currently has focus.
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    /// Whether a text field currently wants keyboard input.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    /// Queues an event produced by the hook thread.
    pub fn push(&self, event: TextInputEvent) {
        let mut events = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if events.len() < 256 {
            events.push(event);
        }
    }

    /// Takes all pending events (called by the UI thread once per frame).
    pub fn take_events(&self) -> Vec<TextInputEvent> {
        let mut events = self
            .events
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *events)
    }
}

/// Lock-free undo/redo requests written by the keyboard hook thread and consumed by the egui
/// update loop (never the audio thread).
#[derive(Default)]
pub struct ShortcutBridge {
    undo_requests: AtomicU32,
    redo_requests: AtomicU32,
}

impl ShortcutBridge {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one undo shortcut press (called from the hook thread).
    pub fn request_undo(&self) {
        self.undo_requests.fetch_add(1, Ordering::Relaxed);
    }

    /// Records one redo shortcut press (called from the hook thread).
    pub fn request_redo(&self) {
        self.redo_requests.fetch_add(1, Ordering::Relaxed);
    }

    /// Takes and clears the number of pending undo requests (called from the UI thread).
    pub fn take_undo(&self) -> u32 {
        self.undo_requests.swap(0, Ordering::AcqRel)
    }

    /// Takes and clears the number of pending redo requests (called from the UI thread).
    pub fn take_redo(&self) -> u32 {
        self.redo_requests.swap(0, Ordering::AcqRel)
    }
}

/// Enumerates every baseview window (`Baseview-*` class) belonging to the current process.
///
/// Baseview creates its window with a unique class name starting with `Baseview-`. Enumerating the
/// whole process (instead of only children of the host-provided parent handle) also finds editors
/// in hosts such as Ableton Live where the passed parent handle is not a direct ancestor of the
/// actual editor window.
pub fn baseview_windows_in_current_process() -> Vec<isize> {
    #[cfg(target_os = "windows")]
    {
        imp::baseview_windows_in_current_process()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Returns the HWND of the baseview window created since `before` was captured, falling back to
/// the last baseview child of `parent_hwnd` when no new window can be identified.
pub fn new_baseview_window(before: &[isize], parent_hwnd: isize) -> isize {
    #[cfg(target_os = "windows")]
    {
        imp::new_baseview_window(before, parent_hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (before, parent_hwnd);
        0
    }
}

/// Returns the root owner window (typically the DAW's main window) of `hwnd`, or `0` when
/// unknown. Used to give hosted plugin editor windows the same owner as the DAW's own FX windows
/// so focusing them does not make the DAW consider its application inactive.
pub fn root_owner_window(hwnd: isize) -> isize {
    #[cfg(target_os = "windows")]
    {
        imp::root_owner_window(hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        0
    }
}

/// Handle to the low-level keyboard hook installed for one open plugin editor. Dropping it
/// unhooks and joins the hook thread.
pub struct EditorShortcutHook {
    #[cfg(target_os = "windows")]
    _inner: imp::HookThread,
}

impl EditorShortcutHook {
    /// Installs the hook for the editor window `target_hwnd`; returns `None` if the hook could
    /// not be installed (the UI buttons and egui fallback shortcuts still work).
    pub fn install(
        target_hwnd: isize,
        bridge: Arc<ShortcutBridge>,
        text_input: Arc<TextInputBridge>,
    ) -> Option<Self> {
        #[cfg(target_os = "windows")]
        {
            imp::HookThread::install(target_hwnd, bridge, text_input)
                .map(|inner| Self { _inner: inner })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (target_hwnd, bridge, text_input);
            None
        }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    use super::*;

    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::sync::mpsc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyState, GetKeyboardLayout, ToUnicodeEx, VK_A, VK_BACK, VK_CAPITAL,
        VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LCONTROL, VK_LMENU,
        VK_LSHIFT, VK_LEFT, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_RCONTROL, VK_RETURN, VK_RIGHT,
        VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT, VK_TAB, VK_UP, VK_Y, VK_Z,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW,
        GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetParent, GetWindowThreadProcessId,
        IsWindow, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, GA_ROOT, GA_ROOTOWNER, GUITHREADINFO, HHOOK, KBDLLHOOKSTRUCT,
        PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    struct HookContext {
        target_hwnd: isize,
        bridge: Arc<ShortcutBridge>,
        text_input: Arc<TextInputBridge>,
        /// Virtual keys whose key-down was swallowed (their key-up is swallowed too).
        swallowed_keys: [bool; 256],
    }

    thread_local! {
        static HOOK_CONTEXT: RefCell<Option<HookContext>> = const { RefCell::new(None) };
    }

    pub(super) struct HookThread {
        thread_id: u32,
        hook: HHOOK,
        thread: Option<JoinHandle<()>>,
    }

    impl HookThread {
        pub(super) fn install(
            target_hwnd: isize,
            bridge: Arc<ShortcutBridge>,
            text_input: Arc<TextInputBridge>,
        ) -> Option<Self> {
            if target_hwnd == 0 {
                return None;
            }
            let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, HHOOK), String>>();
            let thread_bridge = Arc::clone(&bridge);
            let thread = thread::Builder::new()
                .name("together-plugin-shortcuts".to_string())
                .spawn(move || {
                    HOOK_CONTEXT.with(|cell| {
                        *cell.borrow_mut() = Some(HookContext {
                            target_hwnd,
                            bridge: thread_bridge,
                            text_input,
                            swallowed_keys: [false; 256],
                        });
                    });
                    // The hook procedure lives in this module (loaded with the plugin DLL);
                    // for low-level hooks it is called in our own process context. Passing the
                    // executable module handle is the conventional value for LL hooks.
                    let module = unsafe { GetModuleHandleW(None) }.ok();
                    let instance = module
                        .map(|module| HINSTANCE(module.0))
                        .unwrap_or(HINSTANCE(0));
                    // SAFETY: `keyboard_hook` is a valid `HOOKPROC` in this module, `WH_KEYBOARD_LL`
                    // hooks run in the installing process and the thread below pumps messages
                    // until it receives WM_QUIT.
                    match unsafe {
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), instance, 0)
                    } {
                        Ok(hook) => {
                            // Create the thread message queue before publishing readiness so a
                            // later `PostThreadMessageW(WM_QUIT)` from `Drop` cannot fail.
                            let mut msg =
                                unsafe { zeroed::<windows::Win32::UI::WindowsAndMessaging::MSG>() };
                            // SAFETY: `msg` is writable and this only creates the calling
                            // thread's message queue.
                            let _ = unsafe { PeekMessageW(&mut msg, HWND(0), 0, 0, PM_NOREMOVE) };
                            // SAFETY: GetCurrentThreadId only reads the calling thread id.
                            let thread_id = unsafe { GetCurrentThreadId() };
                            if ready_tx.send(Ok((thread_id, hook))).is_ok() {
                                loop {
                                    // SAFETY: `msg` is writable; a null HWND retrieves thread
                                    // messages, which is how low-level hook callbacks are
                                    // delivered.
                                    let status = unsafe { GetMessageW(&mut msg, HWND(0), 0, 0) };
                                    if status.0 <= 0 {
                                        break;
                                    }
                                    // SAFETY: `msg` was filled by GetMessageW.
                                    unsafe {
                                        let _ = TranslateMessage(&msg);
                                        DispatchMessageW(&msg);
                                    }
                                }
                            }
                            // SAFETY: `hook` was installed by this thread and is not used after.
                            unsafe {
                                let _ = UnhookWindowsHookEx(hook);
                            }
                        }
                        Err(err) => {
                            let _ = ready_tx.send(Err(format!("SetWindowsHookExW: {err}")));
                        }
                    }
                    HOOK_CONTEXT.with(|cell| {
                        *cell.borrow_mut() = None;
                    });
                })
                .ok()?;
            match ready_rx.recv_timeout(Duration::from_secs(1)) {
                Ok(Ok((thread_id, hook))) => Some(Self {
                    thread_id,
                    hook,
                    thread: Some(thread),
                }),
                _ => {
                    // Close the channel first: if the hook thread sends "ready" after the
                    // timeout, its send() fails and it leaves the GetMessageW loop and un-hooks
                    // itself instead of making this join() block the DAW UI thread forever.
                    drop(ready_rx);
                    let _ = thread.join();
                    None
                }
            }
        }
    }

    impl Drop for HookThread {
        fn drop(&mut self) {
            // SAFETY: `hook` belongs to this process; unhooking is safe from another thread.
            unsafe {
                let _ = UnhookWindowsHookEx(self.hook);
                let _ = PostThreadMessageW(
                    self.thread_id,
                    WM_QUIT,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Returns the foreground thread's keyboard focus window, if Windows reports one.
    fn focused_window() -> Option<HWND> {
        let mut info = unsafe { zeroed::<GUITHREADINFO>() };
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        // SAFETY: `info` is a valid GUITHREADINFO with `cbSize` set; passing 0 retrieves the
        // foreground thread's focus window.
        if unsafe { GetGUIThreadInfo(0, &mut info) }.0 == 0 {
            return None;
        }
        if info.hwndFocus.0 == 0 {
            None
        } else {
            Some(info.hwndFocus)
        }
    }

    /// Returns `true` when `ancestor` is `window` itself or one of its ancestors.
    fn is_ancestor_or_self(ancestor: HWND, mut window: HWND) -> bool {
        loop {
            if window == ancestor {
                return true;
            }
            // SAFETY: GetParent only queries the window tree and returns null at the root.
            let parent = unsafe { GetParent(window) };
            if parent.0 == 0 {
                return false;
            }
            window = parent;
        }
    }

    /// Returns `true` when `target` (or the plugin window containing it) is the active editor.
    ///
    /// REAPER focuses the baseview child directly, while Ableton Live keeps Windows focus on its
    /// own wrapper/container window (an ancestor of the baseview child) or reports no focus window
    /// at all. In both cases the keyboard hook must consider the editor active while an egui text
    /// field has focus.
    fn is_our_window_focused(target: isize) -> bool {
        if target == 0 {
            return false;
        }
        let target_hwnd = HWND(target);
        // SAFETY: IsWindow only checks whether the handle is still a valid window.
        if !unsafe { IsWindow(target_hwnd) }.as_bool() {
            return false;
        }
        // SAFETY: GetAncestor only queries the window tree.
        let root = unsafe { GetAncestor(target_hwnd, GA_ROOT) };
        let root_owner = HWND(root_owner_window(target));
        let is_host_root = |window: HWND| {
            window.0 != 0 && (window == root_owner || window == root)
        };
        // Returns whether `window` is a host container between the baseview and the DAW root
        // (e.g. Ableton's plugin wrapper). The DAW's main/root window itself must never count:
        // otherwise focusing REAPER would make the hook swallow REAPER's own shortcuts.
        let is_host_container = |window: HWND| {
            window.0 != 0
                && !is_host_root(window)
                && window != target_hwnd
                && is_ancestor_or_self(window, target_hwnd)
        };
        if let Some(focus) = focused_window() {
            // Focus is on the baseview window or one of its children.
            if focus == target_hwnd || is_ancestor_or_self(target_hwnd, focus) {
                return true;
            }
            return is_host_container(focus);
        }
        // Some hosts do not expose a focus window through GetGUIThreadInfo. Fall back to checking
        // whether the editor (or a host container strictly below the DAW root) is the active
        // foreground window.
        // SAFETY: GetForegroundWindow only queries the foreground window.
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.0 == 0 {
            return false;
        }
        if foreground == target_hwnd || is_ancestor_or_self(target_hwnd, foreground) {
            return true;
        }
        if is_host_root(foreground) {
            return false;
        }
        is_host_container(foreground)
    }

    fn key_down(vk: u16) -> bool {
        // SAFETY: GetAsyncKeyState has no precondition and only reads key state.
        (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0
    }

    enum KeyTranslation {
        Event(TextInputEvent),
        /// Swallow the key without producing text (dead key, or key handled another way).
        Swallow,
        /// Let the key reach the normal window message flow.
        Pass,
    }

    fn is_modifier_key(vk: u32) -> bool {
        let vk = vk as u16;
        matches!(
            vk,
            v if v == VK_SHIFT.0
                || v == VK_LSHIFT.0
                || v == VK_RSHIFT.0
                || v == VK_CONTROL.0
                || v == VK_LCONTROL.0
                || v == VK_RCONTROL.0
                || v == VK_MENU.0
                || v == VK_LMENU.0
                || v == VK_RMENU.0
                || v == VK_LWIN.0
                || v == VK_RWIN.0
                || v == VK_CAPITAL.0
                || v == VK_NUMLOCK.0
                || v == VK_SCROLL.0
        )
    }

    /// Translates a key press into an editing event for the focused egui text field.
    ///
    /// REAPER's global shortcut handling swallows printable keys and several editing keys before
    /// they reach the hosted plugin window (only keys like Delete happen to get through), so the
    /// low-level hook captures them while a text field is active and the UI injects the resulting
    /// egui events directly.
    fn translate_text_key(
        target_hwnd: isize,
        keyboard: &KBDLLHOOKSTRUCT,
        ctrl: bool,
        alt: bool,
        shift: bool,
    ) -> KeyTranslation {
        let vk = keyboard.vkCode;
        if ctrl && !alt {
            let key = if vk == VK_A.0 as u32 {
                TextInputKey::A
            } else if vk == VK_Z.0 as u32 {
                TextInputKey::Z
            } else if vk == VK_Y.0 as u32 {
                TextInputKey::Y
            } else {
                return KeyTranslation::Pass;
            };
            return KeyTranslation::Event(TextInputEvent::Key {
                key,
                ctrl: true,
                shift,
                alt: false,
            });
        }
        if alt && !ctrl {
            return KeyTranslation::Pass;
        }
        let key = match vk {
            v if v == VK_BACK.0 as u32 => Some(TextInputKey::Backspace),
            v if v == VK_DELETE.0 as u32 => Some(TextInputKey::Delete),
            v if v == VK_RETURN.0 as u32 => Some(TextInputKey::Enter),
            v if v == VK_ESCAPE.0 as u32 => Some(TextInputKey::Escape),
            v if v == VK_LEFT.0 as u32 => Some(TextInputKey::ArrowLeft),
            v if v == VK_RIGHT.0 as u32 => Some(TextInputKey::ArrowRight),
            v if v == VK_UP.0 as u32 => Some(TextInputKey::ArrowUp),
            v if v == VK_DOWN.0 as u32 => Some(TextInputKey::ArrowDown),
            v if v == VK_HOME.0 as u32 => Some(TextInputKey::Home),
            v if v == VK_END.0 as u32 => Some(TextInputKey::End),
            _ => None,
        };
        if let Some(key) = key {
            return KeyTranslation::Event(TextInputEvent::Key {
                key,
                ctrl,
                shift,
                alt,
            });
        }
        if vk == VK_TAB.0 as u32 {
            return KeyTranslation::Pass;
        }
        let altgr = ctrl && alt;
        let mut key_state = [0u8; 256];
        if shift {
            key_state[VK_SHIFT.0 as usize] = 0x80;
        }
        if ctrl {
            key_state[VK_CONTROL.0 as usize] = 0x80;
            key_state[VK_LCONTROL.0 as usize] = 0x80;
        }
        if alt {
            key_state[VK_MENU.0 as usize] = 0x80;
            key_state[VK_LMENU.0 as usize] = 0x80;
        }
        if altgr {
            // Right Alt / AltGr is reported as Ctrl+Alt on Windows.
            key_state[VK_RMENU.0 as usize] = 0x80;
            key_state[VK_RCONTROL.0 as usize] = 0x80;
        }
        // SAFETY: GetKeyState only reads the toggle state of Caps Lock.
        if (unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1) != 0 {
            key_state[VK_CAPITAL.0 as usize] = 1;
        }
        // SAFETY: both calls only query the host window's thread and its active keyboard layout.
        let host_thread = unsafe { GetWindowThreadProcessId(HWND(target_hwnd), None) };
        let layout = unsafe { GetKeyboardLayout(host_thread) };
        let mut buffer = [0u16; 8];
        // SAFETY: key_state has 256 entries, buffer has 8 UTF-16 code units and the virtual key
        // and scan code come from the keyboard hook notification.
        let count = unsafe {
            ToUnicodeEx(
                keyboard.vkCode,
                keyboard.scanCode,
                &key_state,
                &mut buffer,
                0,
                layout,
            )
        };
        if count > 0 {
            KeyTranslation::Event(TextInputEvent::Text(String::from_utf16_lossy(
                &buffer[..count as usize],
            )))
        } else if count < 0 {
            // Dead key (e.g. accent key on some layouts): swallow it so it does not trigger a
            // REAPER action; Windows keeps the dead-key state for the next translated key.
            KeyTranslation::Swallow
        } else {
            KeyTranslation::Pass
        }
    }

    unsafe extern "system" fn keyboard_hook(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if code >= 0 {
            let message = wparam.0 as u32;
            let is_down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
            let is_up = message == WM_KEYUP || message == WM_SYSKEYUP;
            if is_down || is_up {
                let handled = HOOK_CONTEXT.with(|cell| {
                    let mut borrow = cell.borrow_mut();
                    let Some(context) = borrow.as_mut() else {
                        return false;
                    };
                    if !is_our_window_focused(context.target_hwnd) {
                        return false;
                    }
                    // SAFETY: for low-level keyboard hooks with code >= 0, lparam points to a
                    // valid KBDLLHOOKSTRUCT for the duration of the callback.
                    let keyboard = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
                    // Ignore synthetic (injected) input.
                    if keyboard.flags.0 & 0x10 != 0 {
                        return false;
                    }
                    let vk_index = keyboard.vkCode as usize;
                    if is_up {
                        if vk_index < context.swallowed_keys.len()
                            && context.swallowed_keys[vk_index]
                        {
                            context.swallowed_keys[vk_index] = false;
                            return true;
                        }
                        return false;
                    }
                    let ctrl = key_down(VK_CONTROL.0);
                    let alt = key_down(VK_MENU.0);
                    let shift = key_down(VK_SHIFT.0);
                    if context.text_input.is_active() && !is_modifier_key(keyboard.vkCode) {
                        match translate_text_key(
                            context.target_hwnd,
                            keyboard,
                            ctrl,
                            alt,
                            shift,
                        ) {
                            KeyTranslation::Event(event) => {
                                context.text_input.push(event);
                                if vk_index < context.swallowed_keys.len() {
                                    context.swallowed_keys[vk_index] = true;
                                }
                                return true;
                            }
                            KeyTranslation::Swallow => {
                                if vk_index < context.swallowed_keys.len() {
                                    context.swallowed_keys[vk_index] = true;
                                }
                                return true;
                            }
                            KeyTranslation::Pass => {}
                        }
                    }
                    // Graph undo/redo shortcuts (only when no text field is active, otherwise
                    // the text field handles its own undo/redo above).
                    if !ctrl || alt {
                        return false;
                    }
                    if keyboard.vkCode == VK_Z.0 as u32 {
                        if shift {
                            context.bridge.request_redo();
                        } else {
                            context.bridge.request_undo();
                        }
                        true
                    } else if keyboard.vkCode == VK_Y.0 as u32 && !shift {
                        context.bridge.request_redo();
                        true
                    } else {
                        false
                    }
                });
                if handled {
                    // Swallow the key so REAPER does not perform its own action.
                    return LRESULT(1);
                }
            }
        }
        // SAFETY: forwarding an unhandled hook notification down the chain.
        unsafe { CallNextHookEx(HHOOK(0), code, wparam, lparam) }
    }

    fn is_baseview_class(hwnd: HWND) -> bool {
        let mut buffer = [0u16; 128];
        // SAFETY: `buffer` is writable and `hwnd` is a valid window handle.
        let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
        if length <= 0 {
            return false;
        }
        String::from_utf16_lossy(&buffer[..length as usize]).starts_with("Baseview-")
    }

    unsafe extern "system" fn collect_baseview_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the pointer to the Vec passed by the enumeration functions below and
        // stays valid for the duration of the callback.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        if is_baseview_class(hwnd) && !list.contains(&hwnd.0) {
            list.push(hwnd.0);
        }
        BOOL(1)
    }

    unsafe extern "system" fn collect_top_level(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the pointer to the Vec passed by `baseview_windows_in_current_process`
        // below and stays valid for the duration of the EnumWindows call.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<isize>) };
        let mut process_id = 0u32;
        // SAFETY: both handles are valid; `process_id` is writable.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut process_id));
        }
        // SAFETY: GetCurrentProcessId has no precondition.
        if process_id != unsafe { GetCurrentProcessId() } {
            return BOOL(1);
        }
        if is_baseview_class(hwnd) && !list.contains(&hwnd.0) {
            list.push(hwnd.0);
        }
        // SAFETY: `lparam` still points to the same Vec and EnumChildWindows only enumerates
        // descendants of `hwnd`.
        let _ = unsafe { EnumChildWindows(hwnd, Some(collect_baseview_child), lparam) };
        BOOL(1)
    }

    pub(super) fn root_owner_window(hwnd: isize) -> isize {
        if hwnd == 0 {
            return 0;
        }
        // SAFETY: GetAncestor only queries the window tree; an invalid handle returns 0.
        let root_owner = unsafe { GetAncestor(HWND(hwnd), GA_ROOTOWNER) };
        if root_owner.0 != 0 {
            root_owner.0
        } else {
            // SAFETY: same query for the top-level ancestor as a fallback.
            unsafe { GetAncestor(HWND(hwnd), GA_ROOT) }.0
        }
    }

    pub(super) fn baseview_windows_in_current_process() -> Vec<isize> {
        let mut list: Vec<isize> = Vec::new();
        let list_ptr = &mut list as *mut Vec<isize> as *mut c_void as isize;
        // SAFETY: `list_ptr` stays valid for the duration of EnumWindows; the callback only
        // appends to the Vec and enumerates descendants of each top-level window.
        unsafe {
            let _ = EnumWindows(Some(collect_top_level), LPARAM(list_ptr));
        }
        list
    }

    pub(super) fn new_baseview_window(before: &[isize], parent_hwnd: isize) -> isize {
        let after = baseview_windows_in_current_process();
        if let Some(&hwnd) = after.iter().rev().find(|hwnd| !before.contains(hwnd)) {
            return hwnd;
        }
        // Fallback for environments where the new window could not be diffed: last baseview child
        // of the host-provided parent window.
        if parent_hwnd == 0 {
            return 0;
        }
        let mut children: Vec<isize> = Vec::new();
        let list_ptr = &mut children as *mut Vec<isize> as *mut c_void as isize;
        // SAFETY: `parent_hwnd` is the host-provided parent window and `list_ptr` stays valid for
        // the duration of the enumeration.
        unsafe {
            let _ = EnumChildWindows(
                HWND(parent_hwnd),
                Some(collect_baseview_child),
                LPARAM(list_ptr),
            );
        }
        children.last().copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_bridge_counts_and_clears_requests() {
        let bridge = ShortcutBridge::new();
        assert_eq!(bridge.take_undo(), 0);
        assert_eq!(bridge.take_redo(), 0);
        bridge.request_undo();
        bridge.request_undo();
        bridge.request_redo();
        assert_eq!(bridge.take_undo(), 2);
        assert_eq!(bridge.take_undo(), 0);
        assert_eq!(bridge.take_redo(), 1);
        assert_eq!(bridge.take_redo(), 0);
    }

    #[test]
    fn text_input_bridge_queues_and_takes_events() {
        let bridge = TextInputBridge::new();
        assert!(!bridge.is_active());
        assert!(bridge.take_events().is_empty());
        bridge.set_active(true);
        assert!(bridge.is_active());
        bridge.push(TextInputEvent::Text("é".to_string()));
        bridge.push(TextInputEvent::Key {
            key: TextInputKey::Backspace,
            ctrl: false,
            shift: false,
            alt: false,
        });
        let events = bridge.take_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], TextInputEvent::Text("é".to_string()));
        assert_eq!(
            events[1],
            TextInputEvent::Key {
                key: TextInputKey::Backspace,
                ctrl: false,
                shift: false,
                alt: false
            }
        );
        assert!(bridge.take_events().is_empty());
        bridge.set_active(false);
        assert!(!bridge.is_active());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn shortcut_hook_installs_and_uninstalls_cleanly() {
        let bridge = Arc::new(ShortcutBridge::new());
        let text_input = Arc::new(TextInputBridge::new());
        // The target handle only matters when a key is pressed; installing/uninstalling the
        // hook itself does not require a real window.
        let hook = EditorShortcutHook::install(1, Arc::clone(&bridge), text_input);
        assert!(hook.is_some(), "low-level keyboard hook could not be installed");
        drop(hook);
    }
}
