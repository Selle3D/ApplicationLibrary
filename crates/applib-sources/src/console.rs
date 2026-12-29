//! Runs a program in a console of its own that nobody sees, and reads what it shows there.
//! winget tells how far a download has come only to a console, never to a pipe.
#![allow(unsafe_code)]

use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON};
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

/// Wide enough that no line of winget's is broken.
const WIDTH: i16 = 1000;

struct Console(HPCON);

impl Drop for Console {
    fn drop(&mut self) {
        // SAFETY: made by `CreatePseudoConsole` and closed only here.
        unsafe { ClosePseudoConsole(self.0) }
    }
}

/// Runs `exe` to its end and gives its exit code and all it wrote, escape sequences
/// included. `heard` gets each piece as it comes. An error means that it never started.
pub fn run(
    exe: &Path,
    args: &[&str],
    mut heard: impl FnMut(&[u8]) + Send,
) -> std::io::Result<(u32, Vec<u8>)> {
    let line = command_line(exe, args).ok_or(std::io::ErrorKind::InvalidInput)?;
    // `keys` is what would be typed: nothing, for as long as the program runs.
    let (input, keys) = std::io::pipe()?;
    let (mut shown, output) = std::io::pipe()?;
    let size = COORD { X: WIDTH, Y: 50 };
    // SAFETY: both ends are open; the console takes copies of its own.
    let console = Console(unsafe {
        CreatePseudoConsole(
            size,
            HANDLE(input.as_raw_handle()),
            HANDLE(output.as_raw_handle()),
            0,
        )?
    });
    // Only the console holds these now, so that reading ends when it closes.
    drop((input, output));

    std::thread::scope(|s| {
        let reader = s.spawn(move || {
            let (mut all, mut buffer) = (Vec::new(), [0; 8192]);
            while let Ok(n @ 1..) = shown.read(&mut buffer) {
                heard(&buffer[..n]);
                all.extend_from_slice(&buffer[..n]);
            }
            all
        });
        let code = start(exe, line, &console).and_then(|p| wait(&p));
        // Ends the reading, after what is left has been read.
        drop(console);
        drop(keys);
        let all = reader.join().unwrap_or_default();
        Ok((code?, all))
    })
}

fn start(exe: &Path, mut line: Vec<u16>, console: &Console) -> std::io::Result<OwnedHandle> {
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    let mut bytes = 0;
    // SAFETY: without a list it only tells how large one must be.
    let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut bytes) };
    // As words, for its alignment.
    let mut room = vec![0usize; bytes.div_ceil(size_of::<usize>())];
    let list = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr().cast());
    let mut info = STARTUPINFOEXW::default();
    info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Without these the program would write to this one's own output, where it has any.
    info.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    info.StartupInfo.hStdInput = INVALID_HANDLE_VALUE;
    info.StartupInfo.hStdOutput = INVALID_HANDLE_VALUE;
    info.StartupInfo.hStdError = INVALID_HANDLE_VALUE;
    info.lpAttributeList = list;
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: `room` is as large as was asked for and outlives the list; the console is open
    // and the attribute's value is its handle itself; the strings end in NUL, and `line` may
    // be written to.
    unsafe {
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes)?;
        let started = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            Some(console.0.0 as *const _),
            size_of::<HPCON>(),
            None,
            None,
        )
        .and_then(|()| {
            CreateProcessW(
                PCWSTR(exe.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT,
                None,
                None,
                &info.StartupInfo,
                &mut made,
            )
        });
        DeleteProcThreadAttributeList(list);
        started?;
        drop(OwnedHandle::from_raw_handle(made.hThread.0));
        Ok(OwnedHandle::from_raw_handle(made.hProcess.0))
    }
}

fn wait(process: &OwnedHandle) -> std::io::Result<u32> {
    let handle = HANDLE(process.as_raw_handle());
    let mut code = 1;
    // SAFETY: the process handle is open.
    unsafe {
        if WaitForSingleObject(handle, INFINITE) != WAIT_OBJECT_0 {
            return Err(std::io::Error::last_os_error());
        }
        GetExitCodeProcess(handle, &mut code)?;
    }
    Ok(code)
}

/// Those with a space in quotes. One that holds a quote or ends in a backslash is refused: none
/// of ours does, and those are the ones a program may read in more than one way.
fn command_line(exe: &Path, args: &[&str]) -> Option<Vec<u16>> {
    let mut line = format!("\"{}\"", exe.to_str()?);
    for a in args {
        if a.contains(['"', '\0']) || a.ends_with('\\') {
            return None;
        }
        let quote = if a.is_empty() || a.contains([' ', '\t']) {
            "\""
        } else {
            ""
        };
        line.push_str(&format!(" {quote}{a}{quote}"));
    }
    Some(line.encode_utf16().chain([0]).collect())
}

/// The text without its escape sequences. Moving to another place starts a new line, and
/// moving to the right leaves spaces.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                let mut number = String::new();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        match c {
                            'H' | 'f' => out.push('\n'),
                            'C' => {
                                let n = number.parse().unwrap_or(1).min(WIDTH as usize);
                                out.extend(std::iter::repeat_n(' ', n));
                            }
                            _ => {}
                        }
                        break;
                    }
                    number.push(c);
                }
            }
            // A title, up to a bell or `ESC \`.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_console_shows_as_plain_text() {
        let shown =
            "\x1b[?25l\x1b]0;C:\\winget.exe\x07\x1b[2;1HFound\x1b[3CVLC\x1b[m!\x1b[K\r\nNext";
        assert_eq!(plain(shown), "\nFound   VLC!\r\nNext");
        assert_eq!(plain("cut \x1b[2"), "cut ");
    }

    #[test]
    fn a_program_is_run_to_its_end() {
        let system = std::env::var_os("SystemRoot").unwrap();
        let cmd = Path::new(&system).join(r"System32\cmd.exe");
        let pieces = std::sync::Mutex::new(0);
        let (code, all) = run(&cmd, &["/d", "/c", "echo hello& exit 7"], |_| {
            *pieces.lock().unwrap() += 1;
        })
        .unwrap();
        assert_eq!(code, 7);
        assert!(plain(&String::from_utf8_lossy(&all)).contains("hello"));
        assert!(pieces.into_inner().unwrap() > 0);
        assert!(run(Path::new(r"C:\no\such.exe"), &[], |_| {}).is_err());
        assert_eq!(command_line(&cmd, &["a\"b"]), None);
    }
}
