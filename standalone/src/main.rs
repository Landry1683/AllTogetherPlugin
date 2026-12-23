//! Standalone executable wrapping the AllTogetherPlugin host (`AllTogetherPlugin.exe` on Windows,
//! `AllTogetherPlugin` on Linux).
//!
//! Uses nih-plug's standalone wrapper for the GUI, WASAPI audio (CPAL) and MIDI (midir). The
//! session (graph, modules, macros and hosted plugin states) is automatically saved to
//! `%APPDATA%\AllTogetherPlugin\standalone-autosave.json` on exit and restored on the next launch.
//! Run `AllTogetherPlugin.exe --help` for audio/MIDI device, sample rate, period size and tempo
//! options.
//!
//! WASAPI note: nih-plug's CPAL backend passes a fixed period size to `IAudioClient` while
//! Windows shared mode may deliver a larger buffer (e.g. 1056 frames at 48 kHz), and nih-plug
//! asserts when the received buffer exceeds the configured period. The executable therefore
//! defaults to a safe period size (2048 frames at 48 kHz, scaled with the requested sample rate)
//! and clamps smaller explicit values up to that minimum instead of letting the audio thread
//! panic.

use nih_plug::prelude::*;
use together_plugin::AllTogetherPluginStandalone;

/// Target WASAPI period, in milliseconds. Windows shared mode can return a buffer of roughly
/// 20-22 ms regardless of the requested size; 25 ms leaves headroom before rounding up to a power
/// of two.
#[cfg(target_os = "windows")]
const WASAPI_TARGET_PERIOD_MS: u32 = 25;
/// Hard floor for the WASAPI period size (covers 44.1/48 kHz devices).
#[cfg(target_os = "windows")]
const WASAPI_MIN_PERIOD_SIZE: u32 = 2048;
#[cfg(target_os = "windows")]
const DEFAULT_SAMPLE_RATE: f64 = 48_000.0;

fn main() {
    install_window_icon();
    let args = adjust_standalone_args(std::env::args().collect());
    if !nih_export_standalone_with_args::<AllTogetherPluginStandalone, _>(args) {
        std::process::exit(1);
    }
}

/// Applies the icon embedded in the executable to the top-level standalone window. baseview
/// registers its window class without an icon, so the window would otherwise keep the generic
/// system icon; a small helper thread waits for the window to appear and sends `WM_SETICON`
/// with the big and small icons (the audio thread is never involved).
#[cfg(target_os = "windows")]
fn install_window_icon() {
    let _ = std::thread::Builder::new()
        .name("alltogether-window-icon".to_string())
        .spawn(|| {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
            use windows::Win32::System::LibraryLoader::GetModuleHandleW;
            use windows::Win32::System::Threading::GetCurrentProcessId;
            use windows::Win32::UI::WindowsAndMessaging::{
                EnumWindows, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW,
                GetWindowThreadProcessId, IsWindowVisible, LoadImageW, SendMessageW, ICON_BIG,
                ICON_SMALL, IMAGE_FLAGS, IMAGE_ICON, SM_CXICON, SM_CXSMICON, SM_CYICON,
                SM_CYSMICON, WM_SETICON,
            };

            struct WindowSearch {
                process_id: u32,
                hwnd: Option<HWND>,
            }

            unsafe extern "system" fn find_main_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
                // SAFETY: `lparam` points to the `WindowSearch` owned by `EnumWindows` caller and
                // remains valid for the whole enumeration.
                let search = unsafe { &mut *(lparam.0 as *mut WindowSearch) };
                if search.hwnd.is_some() {
                    return BOOL(0);
                }
                let mut process_id = 0u32;
                // SAFETY: `hwnd` comes from EnumWindows and `process_id` is a valid out pointer.
                unsafe {
                    GetWindowThreadProcessId(hwnd, Some(&mut process_id));
                }
                // SAFETY: visibility and window text queries only inspect an existing window.
                if process_id != search.process_id || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                    return BOOL(1);
                }
                // SAFETY: querying the title length of a window handle from EnumWindows.
                let length = unsafe { GetWindowTextLengthW(hwnd) };
                if length <= 0 {
                    return BOOL(1);
                }
                let mut buffer = vec![0u16; length as usize + 1];
                // SAFETY: `buffer` is sized for the title plus a NUL terminator.
                let copied = unsafe { GetWindowTextW(hwnd, &mut buffer) };
                if copied > 0
                    && String::from_utf16_lossy(&buffer[..copied as usize]) == "AllTogetherPlugin"
                {
                    search.hwnd = Some(hwnd);
                    return BOOL(0);
                }
                BOOL(1)
            }

            for _ in 0..600 {
                let mut search = WindowSearch {
                    process_id: 0,
                    hwnd: None,
                };
                // SAFETY: `GetCurrentProcessId` takes no arguments.
                search.process_id = unsafe { GetCurrentProcessId() };
                let search_ptr = &mut search as *mut WindowSearch as isize;
                // SAFETY: `search_ptr` stays valid until EnumWindows returns; the callback only
                // mutates that `WindowSearch` and reads window metadata.
                unsafe {
                    let _ = EnumWindows(Some(find_main_window), LPARAM(search_ptr));
                }
                if let Some(hwnd) = search.hwnd {
                    // SAFETY: returns the executable module handle; the icon resource with ID 1
                    // is embedded by `standalone/build.rs`.
                    if let Ok(module) = unsafe { GetModuleHandleW(None) } {
                        // SAFETY: system metric queries take no pointers.
                        let (big_width, big_height, small_width, small_height) = unsafe {
                            (
                                GetSystemMetrics(SM_CXICON),
                                GetSystemMetrics(SM_CYICON),
                                GetSystemMetrics(SM_CXSMICON),
                                GetSystemMetrics(SM_CYSMICON),
                            )
                        };
                        // MAKEINTRESOURCE(1): the integer resource ID 1 encoded as a PCWSTR.
                        let resource = PCWSTR(std::ptr::without_provenance::<u16>(1));
                        // SAFETY: `module` is the executable instance and ID 1 is its icon resource.
                        let big = unsafe {
                            LoadImageW(
                                module,
                                resource,
                                IMAGE_ICON,
                                big_width,
                                big_height,
                                IMAGE_FLAGS(0),
                            )
                        };
                        // SAFETY: same icon resource, loaded at the small icon size.
                        let small = unsafe {
                            LoadImageW(
                                module,
                                resource,
                                IMAGE_ICON,
                                small_width,
                                small_height,
                                IMAGE_FLAGS(0),
                            )
                        };
                        if let Ok(icon) = big {
                            // SAFETY: `hwnd` is the live top-level window; `icon` is a valid HICON.
                            unsafe {
                                SendMessageW(
                                    hwnd,
                                    WM_SETICON,
                                    WPARAM(ICON_BIG as usize),
                                    LPARAM(icon.0),
                                );
                            }
                        }
                        if let Ok(icon) = small {
                            // SAFETY: same window, valid HICON for the small icon slot.
                            unsafe {
                                SendMessageW(
                                    hwnd,
                                    WM_SETICON,
                                    WPARAM(ICON_SMALL as usize),
                                    LPARAM(icon.0),
                                );
                            }
                        }
                    }
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        });
}

#[cfg(not(target_os = "windows"))]
fn install_window_icon() {}

/// Smallest power-of-two period (at least 2048 frames) that leaves enough headroom for the
/// CPAL/WASAPI callback at `sample_rate`.
#[cfg(target_os = "windows")]
fn wasapi_min_period_size(sample_rate: f64) -> u32 {
    let sample_rate = if sample_rate.is_finite() && sample_rate > 0.0 {
        sample_rate.max(8_000.0)
    } else {
        DEFAULT_SAMPLE_RATE
    };
    let target = (sample_rate * f64::from(WASAPI_TARGET_PERIOD_MS) / 1_000.0).ceil() as u32;
    target.next_power_of_two().max(WASAPI_MIN_PERIOD_SIZE)
}

/// Adjusts the CLI arguments before handing them to nih-plug's standalone wrapper: injects a safe
/// default `--period-size` for WASAPI / auto (when omitted) and raises too-small explicit values.
#[cfg(target_os = "windows")]
fn adjust_standalone_args(mut args: Vec<String>) -> Vec<String> {
    let mut backend = "auto".to_string();
    let mut sample_rate = DEFAULT_SAMPLE_RATE;
    let mut period_value: Option<u32> = None;
    let mut period_index: Option<usize> = None;
    let mut period_attached = false;

    let mut index = 1;
    while index < args.len() {
        let arg = args[index].clone();
        match arg.as_str() {
            "-b" | "--backend" => {
                if let Some(value) = args.get(index + 1) {
                    backend = value.clone();
                    index += 2;
                    continue;
                }
            }
            "-r" | "--sample-rate" => {
                if let Some(value) = args.get(index + 1) {
                    if let Ok(rate) = value.parse::<f64>() {
                        sample_rate = rate;
                    }
                    index += 2;
                    continue;
                }
            }
            "-p" | "--period-size" => {
                if let Some(value) = args.get(index + 1) {
                    period_value = value.parse::<u32>().ok();
                    period_index = Some(index + 1);
                    period_attached = false;
                    index += 2;
                    continue;
                }
            }
            value if value.starts_with("--backend=") => {
                backend = value["--backend=".len()..].to_string();
            }
            value if value.starts_with("--sample-rate=") => {
                if let Ok(rate) = value["--sample-rate=".len()..].parse::<f64>() {
                    sample_rate = rate;
                }
            }
            value if value.starts_with("--period-size=") => {
                period_value = value["--period-size=".len()..].parse::<u32>().ok();
                period_index = Some(index);
                period_attached = true;
            }
            value if value.starts_with("-b") && value.len() > 2 => {
                backend = value[2..].to_string();
            }
            value if value.starts_with("-r") && value.len() > 2 => {
                if let Ok(rate) = value[2..].parse::<f64>() {
                    sample_rate = rate;
                }
            }
            value if value.starts_with("-p") && value.len() > 2 && !value.starts_with("--") => {
                if let Ok(period) = value[2..].parse::<u32>() {
                    period_value = Some(period);
                    period_index = Some(index);
                    period_attached = true;
                }
            }
            _ => {}
        }
        index += 1;
    }

    let uses_wasapi = backend.eq_ignore_ascii_case("auto") || backend.eq_ignore_ascii_case("wasapi");
    if !uses_wasapi {
        return args;
    }
    let minimum = wasapi_min_period_size(sample_rate);
    match (period_index, period_value) {
        (Some(index), Some(value)) if value < minimum => {
            eprintln!(
                "AllTogetherPlugin: --period-size {value} is below the safe minimum for WASAPI \
                 ({minimum} frames at {sample_rate} Hz); using {minimum}."
            );
            if period_attached {
                if args[index].starts_with("--period-size=") {
                    args[index] = format!("--period-size={minimum}");
                } else {
                    args[index] = format!("-p{minimum}");
                }
            } else {
                args[index] = minimum.to_string();
            }
        }
        (None, _) => {
            args.push("--period-size".to_string());
            args.push(minimum.to_string());
        }
        _ => {}
    }
    args
}

/// On Linux/macOS the WASAPI-specific period workaround does not apply; keep the user's CLI
/// arguments (and nih-plug's own backend defaults) unchanged.
#[cfg(not(target_os = "windows"))]
fn adjust_standalone_args(args: Vec<String>) -> Vec<String> {
    args
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn period_value(args: &[String]) -> Option<u32> {
        args.windows(2)
            .find(|pair| pair[0] == "--period-size" || pair[0] == "-p")
            .and_then(|pair| pair[1].parse().ok())
    }

    #[test]
    fn default_arguments_inject_a_safe_wasapi_period_size() {
        let adjusted = adjust_standalone_args(args(&["AllTogetherPlugin.exe"]));
        assert_eq!(period_value(&adjusted), Some(2048));
        assert_eq!(adjusted[0], "AllTogetherPlugin.exe");
    }

    #[test]
    fn sample_rate_scales_the_default_period_size() {
        let adjusted = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "--sample-rate",
            "96000",
        ]));
        assert_eq!(period_value(&adjusted), Some(4096));
        let adjusted = adjust_standalone_args(args(&["AllTogetherPlugin.exe", "--sample-rate=192000"]));
        assert_eq!(period_value(&adjusted), Some(8192));
        let adjusted = adjust_standalone_args(args(&["AllTogetherPlugin.exe", "-r", "44100"]));
        assert_eq!(period_value(&adjusted), Some(2048));
        let adjusted = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "--sample-rate=96000.0",
        ]));
        assert_eq!(period_value(&adjusted), Some(4096));
    }

    #[test]
    fn attached_short_options_and_clamped_attached_period_are_supported() {
        let unchanged = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "-bwasapi",
            "-r96000",
            "-p4096",
        ]));
        assert_eq!(
            unchanged.iter().filter(|arg| arg.starts_with("-p")).count(),
            1
        );
        assert!(unchanged.iter().any(|arg| arg == "-p4096"));
        let clamped = adjust_standalone_args(args(&["AllTogetherPlugin.exe", "-p512"]));
        assert!(clamped.iter().any(|arg| arg == "-p2048"), "{clamped:?}");
    }

    #[test]
    fn explicit_and_too_small_period_sizes_are_preserved_or_clamped() {
        let untouched = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "--backend",
            "wasapi",
            "--period-size",
            "4096",
        ]));
        assert_eq!(period_value(&untouched), Some(4096));

        let clamped = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "-b",
            "wasapi",
            "-p",
            "512",
        ]));
        assert_eq!(period_value(&clamped), Some(2048));
        let clamped_eq = adjust_standalone_args(args(&[
            "AllTogetherPlugin.exe",
            "--backend=wasapi",
            "--period-size=256",
        ]));
        assert!(clamped_eq
            .iter()
            .any(|arg| arg == "--period-size=2048"));
    }

    #[test]
    fn non_wasapi_backends_are_untouched_and_help_remains_valid() {
        for extra in [["--backend", "dummy"], ["--backend", "jack"]] {
            let original = vec![
                "AllTogetherPlugin.exe".to_string(),
                extra[0].to_string(),
                extra[1].to_string(),
            ];
            assert_eq!(adjust_standalone_args(original.clone()), original);
        }
        let help = adjust_standalone_args(args(&["AllTogetherPlugin.exe", "--help"]));
        assert_eq!(period_value(&help), Some(2048));
    }
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;

    #[test]
    fn non_windows_arguments_are_left_untouched() {
        let original = vec![
            "AllTogetherPlugin".to_string(),
            "--backend".to_string(),
            "auto".to_string(),
        ];
        assert_eq!(adjust_standalone_args(original.clone()), original);
    }
}
