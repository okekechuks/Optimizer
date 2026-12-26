//! The desktop apps installed on this PC, for the picker of apps that keep
//! their internet (GO-045). Read from the Start menu's shortcuts, as Steam's
//! "Add a non-Steam game" list is. Apps from the Microsoft Store have no such
//! shortcut and are not listed; **Other** takes any program by its file.
//!
//! Only a chosen program's file *name* is kept and sent, never its path.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use process_engine::network::check_file_name;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GdiFlush, SelectObject,
};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Controls::{HIMAGELIST, ILD_TRANSPARENT, ImageList_GetIcon};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHFILEINFOW, SHGFI_LARGEICON, SHGFI_SYSICONINDEX, SHGetFileInfoW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, HICON};
use windows::core::{HSTRING, Interface};

/// The side of an icon, in pixels.
const ICON: usize = 32;
/// How deep the Start menu's folders are followed.
const DEPTH: u8 = 4;

pub struct InstalledApp {
    /// The shortcut's name, as the Start menu shows it.
    pub name: String,
    /// The program's file name, lowercase: what is kept online.
    pub executable: String,
    pub icon: Option<SharedPixelBuffer<Rgba8Pixel>>,
}

/// The program a shortcut starts, as the file name to keep online. `None`
/// for a shortcut that is not an app's: an uninstaller, a document, a tool of
/// Windows, a web app that only starts a browser, or this product.
fn program_of(name: &str, target: &Path, arguments: &str, windows_dir: &str) -> Option<String> {
    let file = target.file_name()?.to_str()?.to_lowercase();
    let file = check_file_name(&file).ok()?;
    let inside = format!("{}\\", windows_dir.to_lowercase().trim_end_matches('\\'));
    if target.to_string_lossy().to_lowercase().starts_with(&inside) {
        return None;
    }
    if name.to_lowercase().contains("uninstall") || file.starts_with("unins") {
        return None;
    }
    match file.as_str() {
        // Apps packaged with Squirrel, such as Discord, start through their
        // updater, which is told the real program.
        "update.exe" => check_file_name(&started_by(arguments)?).ok(),
        // A browser's installed web app; the browser is listed itself.
        "chrome_proxy.exe" | "msedge_proxy.exe" => None,
        "game-optimizer.exe" => None,
        // A Linux app's shortcut. Its traffic is not this program's.
        "wsl.exe" | "wslg.exe" => None,
        _ => Some(file),
    }
}

/// The program named by `--processStart` in an updater's arguments.
fn started_by(arguments: &str) -> Option<String> {
    let flag = "--processstart";
    let at = arguments.to_ascii_lowercase().find(flag)?;
    let rest = arguments[at + flag.len()..].trim_start_matches([' ', '=']);
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => rest.split(' ').next()?,
    };
    Some(value.to_owned()).filter(|v| !v.is_empty())
}

/// One entry per program, under its shortest name, in the order of the names.
fn one_per_program<T>(found: Vec<(String, String, T)>) -> Vec<(String, String, T)> {
    let mut by_program: HashMap<String, (String, T)> = HashMap::new();
    for (name, executable, rest) in found {
        let better = by_program
            .get(&executable)
            .is_none_or(|(kept, _)| (name.len(), &name) < (kept.len(), kept));
        if better {
            by_program.insert(executable, (name, rest));
        }
    }
    let mut apps: Vec<_> = by_program
        .into_iter()
        .map(|(executable, (name, rest))| (name, executable, rest))
        .collect();
    apps.sort_by_key(|(name, executable, _)| (name.to_lowercase(), executable.clone()));
    apps
}

/// Every `.lnk` file under `folder`.
fn shortcuts(folder: &Path, depth: u8, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                shortcuts(&path, depth - 1, found);
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            found.push(path);
        }
    }
}

fn text_of(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// A shortcut's target and arguments. COM must be initialised.
fn read(link: &Path) -> windows::core::Result<(PathBuf, String)> {
    let mut target = [0u16; 1024];
    let mut arguments = [0u16; 1024];
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: COM calls with buffers that live through them.
    unsafe {
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = shell.cast()?;
        file.Load(&HSTRING::from(link.as_os_str()), STGM_READ)?;
        shell.GetPath(&mut target, &mut data, 0)?;
        shell.GetArguments(&mut arguments)?;
    }
    Ok((PathBuf::from(text_of(&target)), text_of(&arguments)))
}

/// The pixels of an icon, premultiplied RGBA.
fn pixels(icon: HICON) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: ICON as i32,
        // Negative: the first row is the top one.
        biHeight: -(ICON as i32),
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(ICON as u32, ICON as u32);
    // SAFETY: the bitmap has ICON by ICON pixels of 4 bytes, which is what
    // is read from it, and every object made here is released here.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(dc);
            return None;
        };
        let before = SelectObject(dc, bitmap.into());
        let drawn = DrawIconEx(dc, 0, 0, icon, ICON as i32, ICON as i32, 0, None, DI_NORMAL);
        let _ = GdiFlush();
        if drawn.is_ok() {
            let bgra = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), ICON * ICON);
            for (to, &[b, g, r, a]) in buffer.make_mut_slice().iter_mut().zip(bgra) {
                *to = Rgba8Pixel { r, g, b, a };
            }
        }
        SelectObject(dc, before);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        drawn.ok()?;
    }
    // An old icon has no transparency of its own: what was drawn is opaque.
    let drawn = buffer.make_mut_slice();
    if drawn.iter().all(|p| p.a == 0) {
        for p in drawn {
            if (p.r, p.g, p.b) != (0, 0, 0) {
                p.a = 255;
            }
        }
    }
    Some(buffer)
}

/// The icon Windows shows for `path`, without the arrow it draws on a
/// shortcut. COM must be initialised.
fn icon_of(path: &Path) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let mut info = SHFILEINFOW::default();
    // SAFETY: `info` is as large as the size given. The image list is the
    // shell's own and stays; the icon taken from it is destroyed.
    unsafe {
        let list = SHGetFileInfoW(
            &HSTRING::from(path.as_os_str()),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_SYSICONINDEX | SHGFI_LARGEICON,
        );
        if list == 0 {
            return None;
        }
        let list = HIMAGELIST(list as isize);
        let icon = ImageList_GetIcon(list, info.iIcon, ILD_TRANSPARENT);
        if icon.is_invalid() {
            return None;
        }
        let drawn = pixels(icon);
        let _ = DestroyIcon(icon);
        drawn
    }
}

/// The installed desktop apps. Takes a moment: call it off the UI thread.
pub fn installed() -> Vec<InstalledApp> {
    let windows_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let mut links = Vec::new();
    for root in ["ProgramData", "APPDATA"] {
        if let Some(base) = std::env::var_os(root) {
            let menu = Path::new(&base).join(r"Microsoft\Windows\Start Menu\Programs");
            shortcuts(&menu, DEPTH, &mut links);
        }
    }
    // SAFETY: paired with CoUninitialize below when it succeeds.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let found = links
        .into_iter()
        .filter_map(|link| {
            let (target, arguments) = read(&link).ok()?;
            let name = link.file_stem()?.to_str()?.to_owned();
            let executable = program_of(&name, &target, &arguments, &windows_dir)?;
            target.is_file().then_some((name, executable, link))
        })
        .collect();
    let apps = one_per_program(found)
        .into_iter()
        .map(|(name, executable, link)| InstalledApp {
            name,
            executable,
            icon: icon_of(&link),
        })
        .collect();
    if com.is_ok() {
        // SAFETY: every COM object made above has been released.
        unsafe { CoUninitialize() };
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(name: &str, target: &str, arguments: &str) -> Option<String> {
        program_of(name, Path::new(target), arguments, r"C:\Windows")
    }

    #[test]
    fn a_shortcut_gives_the_file_name_of_its_program() {
        assert_eq!(
            program("Brave", r"C:\Program Files\Brave\Brave.exe", ""),
            Some("brave.exe".into())
        );
    }

    #[test]
    fn what_is_not_an_app_is_left_out() {
        for (name, target) in [
            ("Uninstall Thing", r"C:\Thing\thing.exe"),
            ("Thing", r"C:\Thing\unins000.exe"),
            ("Manual", r"C:\Thing\manual.pdf"),
            ("Command Prompt", r"C:\WINDOWS\system32\cmd.exe"),
            ("Video", r"C:\Program Files\Google\Chrome\chrome_proxy.exe"),
            (
                "Game Optimizer",
                r"C:\Program Files\GameOptimizer\game-optimizer.exe",
            ),
            ("Updater", r"C:\Thing\Update.exe"),
            ("Nothing", ""),
            ("Linux editor", r"C:\Program Files\WSL\wslg.exe"),
        ] {
            assert_eq!(program(name, target, ""), None, "{name}");
        }
        // A folder that only starts like Windows' own is not it.
        assert!(program("Tool", r"C:\WindowsApps2\tool.exe", "").is_some());
    }

    #[test]
    fn an_app_that_starts_through_its_updater_is_named_by_its_program() {
        for arguments in [
            "--processStart Discord.exe",
            r#"--processStart "Discord.exe""#,
            r#"--processStart="Discord.exe" --process-start-args "-x""#,
        ] {
            assert_eq!(
                program("Discord", r"C:\Apps\Discord\Update.exe", arguments),
                Some("discord.exe".into()),
                "{arguments}"
            );
        }
    }

    #[test]
    fn a_program_is_listed_once_under_its_shortest_name() {
        let found = vec![
            ("Tool Safe Mode".to_owned(), "tool.exe".to_owned(), 1),
            ("zeta".to_owned(), "z.exe".to_owned(), 2),
            ("Tool".to_owned(), "tool.exe".to_owned(), 3),
            ("Alpha".to_owned(), "a.exe".to_owned(), 4),
        ];
        let names: Vec<_> = one_per_program(found)
            .into_iter()
            .map(|(name, _, n)| (name, n))
            .collect();
        assert_eq!(
            names,
            [
                ("Alpha".to_owned(), 4),
                ("Tool".to_owned(), 3),
                ("zeta".to_owned(), 2)
            ]
        );
    }

    /// Reads this PC's Start menu, and changes nothing.
    #[test]
    fn every_app_found_here_can_be_kept_online() {
        for app in installed() {
            assert!(!app.name.is_empty());
            assert_eq!(check_file_name(&app.executable), Ok(app.executable.clone()));
            if let Some(icon) = app.icon {
                assert_eq!((icon.width(), icon.height()), (32, 32), "{}", app.name);
            }
        }
    }
}
