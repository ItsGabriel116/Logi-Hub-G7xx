//! Saída dos comandos: terminal na CLI, texto capturado quando o app desktop chama a biblioteca.
//!
//! Os comandos escrevem com `outln!`/`out!` (saída) e `errln!` (erros) em vez de `println!`/`eprintln!`.
//! Normalmente isso vai para o terminal. Dentro de [`capture`], a thread atual guarda o texto num buffer
//! para quem chamou. A captura é por thread, então comandos em threads diferentes não se misturam.

use std::cell::RefCell;
use std::fmt::Arguments;
use std::io::Write;

#[derive(Default)]
struct Buffers {
    out: String,
    err: String,
}

thread_local! {
    static CAPTURE: RefCell<Option<Buffers>> = const { RefCell::new(None) };
}

/// Texto escrito durante uma captura.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Captured {
    pub stdout: String,
    pub stderr: String,
}

#[doc(hidden)]
pub fn write_out(args: Arguments<'_>) {
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            let _ = std::fmt::Write::write_fmt(&mut buf.out, args);
            true
        }
        None => false,
    });
    if !captured {
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_fmt(args);
    }
}

#[doc(hidden)]
pub fn write_err(args: Arguments<'_>) {
    let captured = CAPTURE.with(|c| match c.borrow_mut().as_mut() {
        Some(buf) => {
            let _ = std::fmt::Write::write_fmt(&mut buf.err, args);
            true
        }
        None => false,
    });
    if !captured {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_fmt(args);
    }
}

/// Executa `f` guardando tudo o que ela escrever com `out!`/`outln!`/`errln!` nesta thread.
/// Se `f` entrar em pânico, o texto já escrito é devolvido junto com o pânico.
pub fn capture<R>(f: impl FnOnce() -> R) -> (std::thread::Result<R>, Captured) {
    let previous = CAPTURE.with(|c| c.borrow_mut().replace(Buffers::default()));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let buffers = CAPTURE.with(|c| std::mem::replace(&mut *c.borrow_mut(), previous));
    let buffers = buffers.unwrap_or_default();
    (result, Captured { stdout: buffers.out, stderr: buffers.err })
}

/// Como `print!`, mas respeita [`capture`].
#[macro_export]
macro_rules! out {
    ($($arg:tt)*) => { $crate::output::write_out(format_args!($($arg)*)) };
}

/// Como `println!`, mas respeita [`capture`].
#[macro_export]
macro_rules! outln {
    () => { $crate::output::write_out(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::output::write_out(format_args!("{}\n", format_args!($($arg)*))) };
}

/// Como `eprintln!`, mas respeita [`capture`].
#[macro_export]
macro_rules! errln {
    () => { $crate::output::write_err(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::output::write_err(format_args!("{}\n", format_args!($($arg)*))) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_stdout_and_stderr_separately() {
        let (result, text) = capture(|| {
            crate::out!("a");
            crate::outln!("b {}", 1);
            crate::errln!("erro");
            7
        });
        assert_eq!(result.unwrap(), 7);
        assert_eq!(text.stdout, "ab 1\n");
        assert_eq!(text.stderr, "erro\n");
    }

    #[test]
    fn captures_nest_and_do_not_leak_between_threads() {
        let (_, outer) = capture(|| {
            crate::outln!("fora");
            let (_, inner) = capture(|| crate::outln!("dentro"));
            assert_eq!(inner.stdout, "dentro\n");
            std::thread::spawn(|| {
                let (_, other) = capture(|| crate::outln!("outra thread"));
                assert_eq!(other.stdout, "outra thread\n");
            })
            .join()
            .unwrap();
            crate::outln!("de novo");
        });
        assert_eq!(outer.stdout, "fora\nde novo\n");
    }

    #[test]
    fn a_panic_keeps_the_text_written_before_it() {
        let (result, text) = capture(|| {
            crate::outln!("antes");
            panic!("boom");
        });
        assert!(result.is_err());
        assert_eq!(text.stdout, "antes\n");
    }
}
