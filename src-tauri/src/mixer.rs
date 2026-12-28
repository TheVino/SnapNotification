//! The volume of each program, on a thread that exists only while the list is on screen.
use crate::flyout::{self, Show};
use crate::labels::label;
use crate::media::{Cover, to_cover};
use crate::settings::Lang;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Imaging::*,
        Media::Audio::*,
        Storage::FileSystem::*,
        System::{Com::*, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::DestroyIcon},
    },
    core::*,
};

const SYSTEM: &str = "system";

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct AppVolume {
    /// Path of the program, or "system".
    pub id: String,
    pub name: String,
    pub percent: u8,
    pub muted: bool,
    pub icon: Option<Arc<Cover>>,
}

/// One program may have several.
pub struct Session {
    pub id: String,
    pub name: String,
    pub percent: u8,
    pub muted: bool,
}

enum Ask {
    Set(String, u8),
    ToggleMute(String),
}

static ASK: Mutex<Option<Sender<Ask>>> = Mutex::new(None);

fn ask(new: Option<Sender<Ask>>) {
    // Dropping the old sender ends its thread.
    *ASK.lock().unwrap_or_else(|e| e.into_inner()) = new;
}

fn send(message: Ask) {
    if let Some(to) = &*ASK.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = to.send(message);
    }
}

/// Starts sending the list to the flyout.
pub fn open(lang: Lang) {
    let (to, from) = mpsc::channel();
    ask(Some(to));
    std::thread::spawn(move || run(from, label(lang, "system_sounds")));
}

pub fn close() {
    ask(None);
}

pub fn set(id: &str, percent: u8) {
    send(Ask::Set(id.into(), percent));
}

pub fn toggle_mute(id: &str) {
    send(Ask::ToggleMute(id.into()));
}

fn run(from: Receiver<Ask>, system_name: &str) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut programs = Programs::default();
    let mut shown = None;
    loop {
        let rows = programs.read(system_name);
        if shown.as_ref() != Some(&rows) {
            flyout::show(Show::MixerInfo(rows.clone()));
            shown = Some(rows);
        }
        let first = match from.recv_timeout(Duration::from_secs(1)) {
            Ok(first) => first,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // While a bar is dragged only its last place matters.
        let mut all = vec![first];
        for next in from.try_iter() {
            if let (Some(Ask::Set(old, _)), Ask::Set(new, _)) = (all.last(), &next)
                && old == new
            {
                all.pop();
            }
            all.push(next);
        }
        for one in all {
            programs.carry_out(one);
        }
    }
}

/// Programs by name, system sounds last. The order never depends on the volume, so rows stay put.
pub fn group(sessions: Vec<Session>, system_name: &str) -> Vec<AppVolume> {
    let mut rows = BTreeMap::new();
    for s in sessions {
        let system = s.id == SYSTEM;
        let name = if system { system_name.into() } else { s.name };
        let row = rows.entry((system, name.to_lowercase(), s.id.clone())).or_insert(AppVolume {
            id: s.id,
            name,
            percent: 0,
            muted: true,
            icon: None,
        });
        row.percent = row.percent.max(s.percent);
        row.muted &= s.muted;
    }
    rows.into_values().collect()
}

#[derive(Default)]
struct Programs {
    /// Name and icon by path: reading them is slow, and they do not change.
    known: HashMap<String, (String, Option<Arc<Cover>>)>,
}

impl Programs {
    fn read(&mut self, system_name: &str) -> Vec<AppVolume> {
        let sessions = sessions().unwrap_or_default().into_iter().filter_map(|(id, volume)| {
            let (percent, muted) = unsafe {
                let level = volume.GetMasterVolume().ok()?;
                ((level * 100.0).round() as u8, volume.GetMute().ok()?.as_bool())
            };
            let name = self.about(&id).0.clone();
            Some(Session { id, name, percent, muted })
        });
        let mut rows = group(sessions.collect(), system_name);
        for row in &mut rows {
            row.icon = self.about(&row.id).1.clone();
        }
        rows
    }

    fn about(&mut self, id: &str) -> &(String, Option<Arc<Cover>>) {
        self.known.entry(id.into()).or_insert_with(|| {
            let path = Path::new(id);
            if !path.is_absolute() {
                return (id.into(), None);
            }
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let name = description(id).filter(|d| !d.trim().is_empty()).unwrap_or(stem);
            (name, icon(id).ok().map(Arc::new))
        })
    }

    /// A program that is gone changes nothing.
    fn carry_out(&self, ask: Ask) {
        let (Ask::Set(id, _) | Ask::ToggleMute(id)) = &ask;
        let all = sessions().unwrap_or_default();
        let mine: Vec<_> = all.iter().filter(|s| s.0 == *id).map(|s| &s.1).collect();
        let muted = |v: &ISimpleAudioVolume| unsafe { v.GetMute() }.is_ok_and(|m| m.as_bool());
        let all_muted = mine.iter().all(|v| muted(v));
        for v in mine {
            let _ = unsafe {
                match ask {
                    // Choosing a volume by hand also unmutes, unless it is zero.
                    Ask::Set(_, percent) => v
                        .SetMasterVolume(percent.min(100) as f32 / 100.0, std::ptr::null())
                        .and_then(|_| match percent {
                            0 => Ok(()),
                            _ => v.SetMute(false, std::ptr::null()),
                        }),
                    Ask::ToggleMute(_) => v.SetMute(!all_muted, std::ptr::null()),
                }
            };
        }
    }
}

/// Everything that can play on the default device now, with the id of its program.
fn sessions() -> Result<Vec<(String, ISimpleAudioVolume)>> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        let one = |n| -> Result<Option<(String, ISimpleAudioVolume)>> {
            let session: IAudioSessionControl2 = list.GetSession(n)?.cast()?;
            if session.GetState()? == AudioSessionStateExpired {
                return Ok(None);
            }
            let id = if session.IsSystemSoundsSession() == S_OK {
                SYSTEM.into()
            } else {
                let pid = session.GetProcessId()?;
                if pid == GetCurrentProcessId() {
                    return Ok(None); // our visualizer only listens
                }
                path(pid).unwrap_or_else(|_| format!("PID {pid}"))
            };
            Ok(Some((id, session.cast()?)))
        };
        // One that vanishes meanwhile does not spoil the others.
        Ok((0..list.GetCount()?).filter_map(|n| one(n).ok().flatten()).collect())
    }
}

fn path(pid: u32) -> Result<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let mut buffer = vec![0; 32768];
        let mut length = buffer.len() as u32;
        let text = PWSTR(buffer.as_mut_ptr());
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut length);
        let _ = CloseHandle(process);
        found?;
        Ok(String::from_utf16_lossy(&buffer[..length as usize]))
    }
}

/// UTF-16 at a byte offset, up to its first zero, never past the end of the data.
fn text(data: &[u8], offset: usize, units: usize) -> String {
    let pairs = data.get(offset..).unwrap_or_default().as_chunks::<2>().0.iter().take(units);
    let units = pairs.map(|p| u16::from_le_bytes(*p)).take_while(|u| *u != 0);
    String::from_utf16_lossy(&units.collect::<Vec<_>>())
}

/// The name a program gives itself in its file, as in Task Manager.
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, data.as_mut_ptr() as *mut _).ok()?;
        // Where the value starts in `data`, and the length the file claims.
        let value = |key: &str| -> Option<(usize, usize)> {
            let (mut at, mut length) = (std::ptr::null_mut(), 0);
            let key = HSTRING::from(key);
            let found = VerQueryValueW(data.as_ptr() as *const _, &key, &mut at, &mut length);
            let start = (at as usize).wrapping_sub(data.as_ptr() as usize);
            (found.as_bool() && length > 0).then_some((start, length as usize))
        };
        // Only the first language and code page are used.
        let (start, _) = value("\\VarFileInfo\\Translation")?;
        let &[a, b, c, d] = data.get(start..)?.first_chunk()?;
        let (language, page) = (u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d]));
        let key = format!("\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription");
        let (start, units) = value(&key)?;
        Some(text(&data, start, units))
    }
}

fn icon(path: &str) -> Result<Cover> {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let size = size_of::<SHFILEINFOW>() as u32;
        let what = SHGFI_ICON | SHGFI_LARGEICON;
        SHGetFileInfoW(&HSTRING::from(path), Default::default(), Some(&mut info), size, what);
        if info.hIcon.is_invalid() {
            return Err(E_FAIL.into());
        }
        let picture = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .and_then(|wic: IWICImagingFactory| {
                to_cover(&wic, &wic.CreateBitmapFromHICON(info.hIcon)?.cast()?)
            });
        let _ = DestroyIcon(info.hIcon);
        picture
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, percent: u8, muted: bool) -> Session {
        Session { id: id.into(), name: id.into(), percent, muted }
    }

    #[test]
    fn one_row_per_program_and_system_sounds_last() {
        let all =
            vec![s("system", 50, false), s("b", 40, true), s("a", 10, false), s("b", 80, false)];
        let rows = group(all, "Sistema");
        let short: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.percent, r.muted)).collect();
        // The loudest session speaks for the program; muted only when all of them are.
        assert_eq!(short, [("a", 10, false), ("b", 80, false), ("Sistema", 50, false)]);
    }

    #[test]
    fn no_sessions_no_rows() {
        assert!(group(vec![], "Sistema").is_empty());
    }

    #[test]
    fn a_text_ends_at_its_first_zero_and_inside_the_data() {
        let data: Vec<u8> = "Nome\0lixo".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(text(&data, 0, 9), "Nome");
        assert_eq!(text(&data, 10, 4), "lixo");
        assert_eq!(text(&data, 10, 500), "lixo"); // a damaged file may claim any length
        assert_eq!(text(&data, 900, 5), "");
    }

    #[test]
    fn a_real_program_tells_its_name() {
        let name = description("C:\\Windows\\explorer.exe").unwrap();
        assert!(name.contains("Windows") && !name.contains('\0'), "{name:?}");
    }

    /// Needs a playback device.
    #[test]
    #[ignore]
    fn our_own_visualizer_is_not_a_program_with_sound() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _listening = crate::taskbar::sound::Sound::open().unwrap();
        let us = path(std::process::id()).unwrap();
        assert!(sessions().unwrap().iter().all(|s| s.0 != us));
    }

    /// Not a check, a way to look at this PC. Prints no names.
    #[test]
    #[ignore]
    fn real_sessions() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let rows = Programs::default().read("Sistema");
        let icons = rows.iter().filter(|r| r.icon.is_some()).count();
        println!("{} rows, {icons} with an icon", rows.len());
        assert!(rows.iter().all(|r| !r.name.is_empty()));
    }
}
