//! Asking the person at the terminal.

use std::io::{self, IsTerminal, Read, Write};
use std::os::fd::{AsFd, AsRawFd};

/// Whether someone is there to answer a prompt: standard input and standard
/// error are both terminals.
pub fn interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// One line from `input`, without its line ending; `None` at the end of input.
pub fn read_line(input: &mut impl Read) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        match input.read(&mut byte) {
            Ok(0) if bytes.is_empty() => return Ok(None),
            Ok(0) => break,
            Ok(_) if byte[0] == b'\n' => break,
            Ok(_) => bytes.push(byte[0]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    String::from_utf8(bytes).map(Some).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the line is not UTF-8"))
}

/// Writes `prompt` to `out` and reads a line from `terminal` without showing
/// what is typed. Echo is off before the prompt appears and is restored
/// afterwards, even when reading fails.
pub fn read_hidden<T: AsFd + Read>(terminal: &mut T, out: &mut impl Write, prompt: &str) -> io::Result<String> {
    let fd = terminal.as_fd().as_raw_fd();
    let mut state = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr fills the struct when it returns 0, and it is only
    // read after that.
    let before = unsafe {
        if libc::tcgetattr(fd, state.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        state.assume_init()
    };
    let set = |state: &libc::termios| {
        // SAFETY: a termios obtained from tcgetattr on this descriptor.
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, state) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    };
    let mut quiet = before;
    quiet.c_lflag &= !libc::ECHO;
    set(&quiet)?;
    let read = (|| {
        write!(out, "{prompt}")?;
        out.flush()?;
        read_line(terminal)
    })();
    let restored = set(&before);
    // The Enter that was typed was not shown either.
    let _ = writeln!(out);
    restored?;
    read?.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no password was typed"))
}
