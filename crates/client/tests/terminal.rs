//! The password prompt, on a pseudo-terminal: what is typed is not shown, and
//! the terminal shows what it typed again afterwards.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};

use notes_client::terminal::read_hidden;

/// (the side a terminal emulator holds, the side a program reads)
fn pty() -> (File, File) {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: openpty writes two descriptors when it returns 0; each is
    // owned by exactly one File below.
    unsafe {
        assert_eq!(libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
        (File::from_raw_fd(master), File::from_raw_fd(slave))
    }
}

fn echoes(terminal: &File) -> bool {
    let mut state = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: tcgetattr fills the struct when it returns 0.
    unsafe {
        assert_eq!(libc::tcgetattr(terminal.as_raw_fd(), state.as_mut_ptr()), 0);
        state.assume_init().c_lflag & libc::ECHO != 0
    }
}

#[test]
fn the_password_is_not_shown_and_echo_comes_back() {
    let (mut master, slave) = pty();
    assert!(echoes(&slave), "a new terminal echoes");
    let reader = std::thread::spawn(move || {
        let mut terminal = slave;
        let mut out = terminal.try_clone().unwrap();
        let password = read_hidden(&mut terminal, &mut out, "Password: ");
        (password, terminal)
    });

    // Type only once the prompt is up, as a person would.
    let mut shown = Vec::new();
    let mut chunk = [0_u8; 256];
    while !String::from_utf8_lossy(&shown).contains("Password: ") {
        let n = master.read(&mut chunk).unwrap();
        shown.extend_from_slice(&chunk[..n]);
    }
    master.write_all(b"s3cret pass\n").unwrap();

    let (password, terminal) = reader.join().unwrap();
    assert_eq!(password.unwrap(), "s3cret pass");
    assert!(echoes(&terminal), "echo is back on");

    // Everything the terminal showed: the prompt and a line break, never the
    // password. Reading ends once the program's side is closed.
    drop(terminal);
    loop {
        match master.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => shown.extend_from_slice(&chunk[..n]),
        }
    }
    let shown = String::from_utf8_lossy(&shown);
    assert!(!shown.contains("s3cret"), "the password was shown: {shown:?}");
    assert_eq!(shown, "Password: \r\n");
}

#[test]
fn echo_comes_back_when_input_ends() {
    let (master, slave) = pty();
    let mut terminal = slave;
    let mut out = Vec::new();
    // Ctrl-D on an empty line: the end of input.
    let mut typist = master.try_clone().unwrap();
    let typing = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        typist.write_all(&[4]).unwrap();
    });
    let result = read_hidden(&mut terminal, &mut out, "Password: ");
    typing.join().unwrap();
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    assert!(echoes(&terminal));
    assert_eq!(out, b"Password: \n");
    drop(master);
}
