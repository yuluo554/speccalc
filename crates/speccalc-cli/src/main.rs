use std::io::Write;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    match speccalc_core::run(&argv, &mut buf) {
        Ok(code) => {
            let translated = speccalc_core::run::crlf_translate(&buf);
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            let _ = lock.write_all(&translated);
            let _ = lock.flush();
            std::process::exit(code);
        }
        Err(err) => {
            let translated = speccalc_core::run::crlf_translate(&buf);
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            let _ = lock.write_all(&translated);
            let _ = lock.flush();
            let text = speccalc_core::run::render_error(&err);
            eprint!("{}", speccalc_core::run::crlf_translate_str(&text));
            std::process::exit(err.exit_code());
        }
    }
}
