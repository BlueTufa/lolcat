use ansi_term::Colour;
use rand::Rng;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug)]
enum AppError {
    Usage(String),
    Io(io::Error),
}

impl From<io::Error> for AppError {
    fn from(error: io::Error) -> Self {
        AppError::Io(error)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Input {
    File(PathBuf),
    Stdin,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => report_error(error),
    }
}

fn report_error(error: AppError) -> ExitCode {
    match error {
        // `head` (or closing the terminal) closing the pipe is normal
        // Unix behaviour, not an error worth a panic or a stderr message.
        AppError::Io(ref error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        AppError::Io(error) => {
            let _ = writeln!(io::stderr(), "lolcat: {}", error);
            ExitCode::FAILURE
        }
        AppError::Usage(message) => {
            let _ = writeln!(io::stderr(), "lolcat: {}", message);
            let _ = writeln!(io::stderr(), "Usage: lolcat [file ...]");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<(), AppError> {
    let inputs = parse_args(env::args_os().skip(1)).map_err(AppError::Usage)?;

    // Apple Terminal sets TERM=xterm-256color but has no 24-bit colour
    // support (COLORTERM is unset), so `Colour::RGB` sequences would be
    // rendered monochrome. Fall back to the 256-colour cube unless the
    // terminal explicitly advertises truecolour.
    let use_color = should_color(
        io::stdout().is_terminal(),
        env::var_os("NO_COLOR").is_some(),
        env::var("TERM").ok().as_deref(),
    );
    let truecolor = supports_truecolor(env::var("COLORTERM").ok().as_deref());

    let mut index: i32 = rand::thread_rng().gen_range(0, 255);
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    for input in inputs {
        match input {
            Input::Stdin => process_reader(
                io::stdin().lock(),
                &mut out,
                &mut index,
                use_color,
                truecolor,
            )?,
            Input::File(path) => {
                let file = File::open(&path)?;
                process_reader(
                    BufReader::new(file),
                    &mut out,
                    &mut index,
                    use_color,
                    truecolor,
                )?
            }
        }
    }

    out.flush()?;
    Ok(())
}

/// Accepts zero or more files, and `-` for stdin. With no arguments it reads
/// stdin. Each argument is coloured in turn, as `cat` reads each file.
fn parse_args<I>(args: I) -> Result<Vec<Input>, String>
where
    I: IntoIterator<Item = OsString>,
{
    let inputs: Vec<Input> = args
        .into_iter()
        .map(|arg| {
            if arg == OsStr::new("-") {
                Input::Stdin
            } else {
                Input::File(PathBuf::from(arg))
            }
        })
        .collect();
    Ok(if inputs.is_empty() {
        vec![Input::Stdin]
    } else {
        inputs
    })
}

fn should_color(is_terminal: bool, no_color: bool, term: Option<&str>) -> bool {
    if !is_terminal || no_color {
        return false;
    }
    matches!(term, Some(term) if !term.is_empty() && term != "dumb")
}

fn supports_truecolor(colorterm: Option<&str>) -> bool {
    matches!(
        colorterm,
        Some(value)
            if value.eq_ignore_ascii_case("truecolor")
                || value.eq_ignore_ascii_case("24bit")
    )
}

fn rainbow(seed: f64, truecolor: bool) -> Colour {
    let (red, green, blue) = rainbow_rgb(seed);
    if truecolor {
        Colour::RGB(red, green, blue)
    } else {
        Colour::Fixed(quantize_256(red, green, blue))
    }
}

fn rainbow_rgb(seed: f64) -> (u8, u8, u8) {
    let freq = 1.13;
    let factor = seed / 16.0;

    let red = (freq * factor).sin().mul_add(127.0, 128.0) as u8;
    let green = (freq * factor + 2.0 * std::f64::consts::PI / 3.0)
        .sin()
        .mul_add(127.0, 128.0) as u8;
    let blue = (freq * factor + 4.0 * std::f64::consts::PI / 3.0)
        .sin()
        .mul_add(127.0, 128.0) as u8;

    (red, green, blue)
}

/// Map an 8-bit-per-channel colour onto the 6x6x6 colour cube (16..=231)
/// of the 256-colour palette.
fn quantize_256(red: u8, green: u8, blue: u8) -> u8 {
    fn cube(value: u8) -> u8 {
        ((u32::from(value) * 5 + 127) / 255) as u8
    }

    16 + 36 * cube(red) + 6 * cube(green) + cube(blue)
}

fn process_reader<R: BufRead>(
    mut reader: R,
    out: &mut impl Write,
    index: &mut i32,
    use_color: bool,
    truecolor: bool,
) -> io::Result<()> {
    let mut raw = Vec::new();
    loop {
        raw.clear();
        if reader.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        let (content, has_newline) = strip_line_terminator(&raw);
        // Decode as bytes and replace invalid UTF-8 rather than failing
        // the whole input on the first bad byte (e.g. Latin-1 files).
        let text = String::from_utf8_lossy(content);
        write_colored_line(&text, has_newline, index, use_color, truecolor, out)?;
        // Flush per line so streaming input appears promptly and a
        // closed pipe is noticed instead of after the whole input.
        out.flush()?;
    }
    Ok(())
}

/// Split off a trailing `\n`, and a `\r` immediately before it, so CRLF
/// files and stdin are handled identically. A lone `\r` (no `\n`) is
/// preserved as content.
fn strip_line_terminator(raw: &[u8]) -> (&[u8], bool) {
    match raw.strip_suffix(b"\n") {
        Some(content) => (content.strip_suffix(b"\r").unwrap_or(content), true),
        None => (raw, false),
    }
}

fn write_colored_line(
    text: &str,
    has_newline: bool,
    index: &mut i32,
    use_color: bool,
    truecolor: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    if !use_color {
        out.write_all(text.as_bytes())?;
        if has_newline {
            out.write_all(b"\n")?;
        }
        return Ok(());
    }

    // One buffered write per line instead of a `print!` (and stdout lock)
    // per character. `index` is shared across lines so the gradient
    // flows continuously instead of restarting on every line.
    let mut line = String::with_capacity(text.len() * 16 + 1);
    for ch in text.chars() {
        let colour = rainbow(f64::from(*index), truecolor);
        line.push_str(&colour.paint(ch.to_string()).to_string());
        *index += 1;
    }
    if has_newline {
        line.push('\n');
    }
    out.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn quantize_256_maps_to_cube() {
        assert_eq!(quantize_256(0, 0, 0), 16);
        assert_eq!(quantize_256(255, 255, 255), 231);
        assert_eq!(quantize_256(255, 0, 0), 196);
        assert_eq!(quantize_256(0, 255, 0), 46);
        assert_eq!(quantize_256(0, 0, 255), 21);
    }

    #[test]
    fn rainbow_rgb_varies_with_seed() {
        // u8 return types guarantee the range; check the wave actually moves.
        assert_ne!(rainbow_rgb(0.0), rainbow_rgb(1.0));
        assert_ne!(rainbow_rgb(0.0), rainbow_rgb(17.0));
    }

    #[test]
    fn supports_truecolor_only_from_colorterm() {
        assert!(supports_truecolor(Some("truecolor")));
        assert!(supports_truecolor(Some("24bit")));
        assert!(supports_truecolor(Some("TRUECOLOR")));
        assert!(!supports_truecolor(Some("yes")));
        assert!(!supports_truecolor(None));
    }

    #[test]
    fn should_color_requires_terminal_and_no_opt_outs() {
        assert!(should_color(true, false, Some("xterm-256color")));
        assert!(!should_color(false, false, Some("xterm-256color")));
        assert!(!should_color(true, true, Some("xterm-256color")));
        assert!(!should_color(true, false, Some("dumb")));
        assert!(!should_color(true, false, None));
        assert!(!should_color(true, false, Some("")));
    }

    #[test]
    fn parse_args_accepts_stdin_file_and_dash() {
        assert_eq!(parse_args(Vec::<OsString>::new()), Ok(vec![Input::Stdin]));
        assert_eq!(
            parse_args(vec![OsString::from("-")]),
            Ok(vec![Input::Stdin])
        );
        assert_eq!(
            parse_args(vec![OsString::from("file.txt")]),
            Ok(vec![Input::File(PathBuf::from("file.txt"))])
        );
    }

    #[test]
    fn parse_args_accepts_multiple_files() {
        assert_eq!(
            parse_args(vec![OsString::from("a"), OsString::from("b")]),
            Ok(vec![
                Input::File(PathBuf::from("a")),
                Input::File(PathBuf::from("b")),
            ])
        );
        assert_eq!(
            parse_args(vec![OsString::from("-"), OsString::from("a")]),
            Ok(vec![Input::Stdin, Input::File(PathBuf::from("a"))])
        );
    }

    #[cfg(unix)]
    #[test]
    fn parse_args_accepts_non_utf8_filename() {
        use std::os::unix::ffi::OsStringExt;

        use std::os::unix::ffi::OsStrExt;

        let arg = OsString::from_vec(vec![b'b', b'a', b'd', b'-', 0xff, b'.', b't', b'x', b't']);
        match parse_args(vec![arg]) {
            Ok(inputs) => match inputs.as_slice() {
                [Input::File(path)] => assert_eq!(path.as_os_str().as_bytes(), b"bad-\xff.txt"),
                other => panic!("expected one file input, got {:?}", other),
            },
            other => panic!("expected an input, got {:?}", other),
        }
    }

    #[test]
    fn strip_line_terminator_handles_crlf_and_missing_newline() {
        assert_eq!(
            strip_line_terminator(b"hello\n"),
            (b"hello".as_slice(), true)
        );
        assert_eq!(
            strip_line_terminator(b"hello\r\n"),
            (b"hello".as_slice(), true)
        );
        assert_eq!(
            strip_line_terminator(b"hello"),
            (b"hello".as_slice(), false)
        );
        assert_eq!(strip_line_terminator(b"\n"), (b"".as_slice(), true));
        assert_eq!(
            strip_line_terminator(b"hello\r"),
            (b"hello\r".as_slice(), false)
        );
    }

    #[test]
    fn write_colored_line_uses_256_fallback_and_advances_index() {
        let mut out = Vec::new();
        let mut index = 10;
        write_colored_line("ab", true, &mut index, true, false, &mut out).unwrap();

        assert_eq!(index, 12);
        let output = String::from_utf8(out).unwrap();
        assert!(
            output.contains("38;5;"),
            "expected 256-colour escape: {:?}",
            output
        );
        assert!(
            !output.contains("38;2;"),
            "must not emit truecolour: {:?}",
            output
        );
        assert!(output.ends_with('\n'));
        assert!(output.contains('a') && output.contains('b'));
    }

    #[test]
    fn write_colored_line_uses_truecolor_when_advertised() {
        let mut out = Vec::new();
        let mut index = 0;
        write_colored_line("a", false, &mut index, true, true, &mut out).unwrap();

        let output = String::from_utf8(out).unwrap();
        assert!(
            output.contains("38;2;"),
            "expected truecolour escape: {:?}",
            output
        );
        assert!(!output.ends_with('\n'));
    }

    #[test]
    fn write_colored_line_is_plain_when_color_disabled() {
        let mut out = Vec::new();
        let mut index = 7;
        write_colored_line("ab", true, &mut index, false, false, &mut out).unwrap();

        assert_eq!(out, b"ab\n");
        assert_eq!(index, 7);
    }

    #[test]
    fn process_reader_is_lossy_and_preserves_missing_final_newline() {
        let mut out = Vec::new();
        let mut index = 0;
        let input = Cursor::new(vec![b'b', 0xff, b'\n', b'o', b'k']);
        process_reader(input, &mut out, &mut index, false, false).unwrap();

        assert_eq!(out, "b\u{FFFD}\nok".as_bytes());
    }

    #[test]
    fn process_reader_normalizes_crlf() {
        let mut out = Vec::new();
        let mut index = 0;
        let input = Cursor::new(b"a\r\nb\r\n".to_vec());
        process_reader(input, &mut out, &mut index, false, false).unwrap();

        assert_eq!(out, b"a\nb\n");
    }

    // ---- helpers -------------------------------------------------------

    fn args_of(names: &[&str]) -> Vec<OsString> {
        names.iter().map(OsString::from).collect()
    }

    /// Every write fails; used to check error propagation from `write_all`.
    struct WriteFailWriter;

    impl Write for WriteFailWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("write failed"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Writes succeed but flush fails; used to check `process_reader`
    /// surfaces per-line flush errors (e.g. a closed pipe).
    struct FlushFailWriter;

    impl Write for FlushFailWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "flush failed"))
        }
    }

    /// Every read fails; wrapped in a `BufReader` for `process_reader`.
    struct FailingRead;

    impl io::Read for FailingRead {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failed"))
        }
    }

    fn process_bytes(input: &[u8], index: &mut i32, use_color: bool, truecolor: bool) -> Vec<u8> {
        let mut out = Vec::new();
        process_reader(
            Cursor::new(input.to_vec()),
            &mut out,
            index,
            use_color,
            truecolor,
        )
        .unwrap();
        out
    }

    // ---- report_error --------------------------------------------------

    #[test]
    fn report_error_maps_broken_pipe_to_success() {
        let error = AppError::Io(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"));
        assert_eq!(report_error(error), ExitCode::SUCCESS);
    }

    #[test]
    fn report_error_maps_io_errors_to_failure() {
        let error = AppError::Io(io::Error::other("boom"));
        assert_eq!(report_error(error), ExitCode::FAILURE);
    }

    #[test]
    fn report_error_maps_usage_errors_to_two() {
        assert_eq!(
            report_error(AppError::Usage("nope".to_string())),
            ExitCode::from(2)
        );
    }

    #[test]
    fn app_error_from_io_error_wraps_it() {
        match AppError::from(io::Error::new(io::ErrorKind::NotFound, "missing")) {
            AppError::Io(error) => assert_eq!(error.kind(), io::ErrorKind::NotFound),
            AppError::Usage(_) => panic!("expected an Io error"),
        }
    }

    // ---- quantize_256 --------------------------------------------------

    #[test]
    fn quantize_256_maps_secondary_colours_and_grey() {
        assert_eq!(quantize_256(255, 255, 0), 226); // yellow
        assert_eq!(quantize_256(0, 255, 255), 51); // cyan
        assert_eq!(quantize_256(255, 0, 255), 201); // magenta
        assert_eq!(quantize_256(128, 128, 128), 145); // mid grey
    }

    #[test]
    fn quantize_256_cube_boundaries() {
        // The 6 cube levels switch at 26, 77, 128, 179 and 230.
        for (value, expected) in [
            (0u8, 16u8),
            (25, 16),
            (26, 52),
            (76, 52),
            (77, 88),
            (127, 88),
            (128, 124),
            (178, 124),
            (179, 160),
            (229, 160),
            (230, 196),
            (255, 196),
        ] {
            assert_eq!(quantize_256(value, 0, 0), expected, "red={}", value);
            let level = (expected - 16) / 36;
            assert_eq!(quantize_256(0, value, 0), 16 + 6 * level, "green={}", value);
            assert_eq!(quantize_256(0, 0, value), 16 + level, "blue={}", value);
        }
    }

    #[test]
    fn quantize_256_stays_in_palette_and_is_monotonic() {
        for channel in 0..=255u8 {
            let r = quantize_256(channel, 0, 0);
            let g = quantize_256(0, channel, 0);
            let b = quantize_256(0, 0, channel);
            assert!((16..=231).contains(&r), "red {}", channel);
            assert!((16..=231).contains(&g), "green {}", channel);
            assert!((16..=231).contains(&b), "blue {}", channel);
            if channel > 0 {
                assert!(r >= quantize_256(channel - 1, 0, 0));
                assert!(g >= quantize_256(0, channel - 1, 0));
                assert!(b >= quantize_256(0, 0, channel - 1));
            }
        }
    }

    // ---- rainbow / rainbow_rgb -----------------------------------------

    #[test]
    fn rainbow_rgb_seed_zero_is_exact() {
        assert_eq!(rainbow_rgb(0.0), (128, 237, 18));
    }

    #[test]
    fn rainbow_rgb_other_seeds_are_exact() {
        assert_eq!(rainbow_rgb(1.0), (136, 233, 13));
        assert_eq!(rainbow_rgb(-1.0), (119, 242, 22));
    }

    #[test]
    fn rainbow_rgb_channels_are_phase_shifted() {
        // At seed 0 green is near its peak and blue near its trough.
        let (red, green, blue) = rainbow_rgb(0.0);
        assert!(green > red && red > blue);
        assert_eq!(rainbow_rgb(0.0), rainbow_rgb(0.0)); // deterministic
    }

    #[test]
    fn rainbow_uses_rgb_when_truecolor() {
        assert_eq!(rainbow(0.0, true), Colour::RGB(128, 237, 18));
        assert_eq!(rainbow(1.0, true), Colour::RGB(136, 233, 13));
    }

    #[test]
    fn rainbow_uses_fixed_cube_when_not_truecolor() {
        assert_eq!(rainbow(0.0, false), Colour::Fixed(154));
        for seed in [0.0, 1.0, 10.0, 100.0, 254.0] {
            assert_eq!(
                rainbow(seed, false),
                Colour::Fixed(quantize_256(
                    rainbow_rgb(seed).0,
                    rainbow_rgb(seed).1,
                    rainbow_rgb(seed).2
                ))
            );
        }
    }

    // ---- supports_truecolor / should_color ------------------------------

    #[test]
    fn supports_truecolor_accepts_truecolor_spellings() {
        for value in [
            "truecolor",
            "TrueColor",
            "TRUECOLOR",
            "24bit",
            "24BIT",
            "24Bit",
        ] {
            assert!(supports_truecolor(Some(value)), "{}", value);
        }
    }

    #[test]
    fn supports_truecolor_rejects_other_values() {
        for value in [
            "",
            " ",
            " truecolor",
            "truecolor ",
            "1",
            "yes",
            "true",
            "24-bit",
        ] {
            assert!(!supports_truecolor(Some(value)), "{:?}", value);
        }
    }

    #[test]
    fn should_color_truth_table() {
        let cases = [
            (true, false, Some("xterm-256color"), true),
            (true, false, Some("xterm"), true),
            (true, false, Some("vt100"), true),
            (false, false, Some("xterm-256color"), false),
            (true, true, Some("xterm-256color"), false),
            (true, false, Some("dumb"), false),
            (true, false, None, false),
            (true, false, Some(""), false),
            (false, true, None, false),
        ];
        for (is_terminal, no_color, term, expected) in cases {
            assert_eq!(
                should_color(is_terminal, no_color, term),
                expected,
                "terminal={} no_color={} term={:?}",
                is_terminal,
                no_color,
                term
            );
        }
    }

    // ---- parse_args ----------------------------------------------------

    #[test]
    fn parse_args_accepts_paths_and_empty_string() {
        assert_eq!(
            parse_args(args_of(&["relative/path.txt"])),
            Ok(vec![Input::File(PathBuf::from("relative/path.txt"))])
        );
        assert_eq!(
            parse_args(args_of(&["/absolute/path"])),
            Ok(vec![Input::File(PathBuf::from("/absolute/path"))])
        );
        assert_eq!(
            parse_args(args_of(&["file with spaces.txt"])),
            Ok(vec![Input::File(PathBuf::from("file with spaces.txt"))])
        );
        // No flag parsing: these are filenames, not options.
        assert_eq!(
            parse_args(args_of(&["--"])),
            Ok(vec![Input::File(PathBuf::from("--"))])
        );
        assert_eq!(
            parse_args(args_of(&["--help"])),
            Ok(vec![Input::File(PathBuf::from("--help"))])
        );
        assert_eq!(
            parse_args(args_of(&[""])),
            Ok(vec![Input::File(PathBuf::from(""))])
        );
    }

    #[test]
    fn parse_args_accepts_three_files_and_dashes() {
        assert_eq!(
            parse_args(args_of(&["a", "b", "c"])),
            Ok(vec![
                Input::File(PathBuf::from("a")),
                Input::File(PathBuf::from("b")),
                Input::File(PathBuf::from("c")),
            ])
        );
        assert_eq!(
            parse_args(args_of(&["a", "-"])),
            Ok(vec![Input::File(PathBuf::from("a")), Input::Stdin])
        );
        assert_eq!(
            parse_args(args_of(&["-", "-"])),
            Ok(vec![Input::Stdin, Input::Stdin])
        );
    }

    #[test]
    fn parse_args_accepts_any_iterator() {
        assert_eq!(parse_args(std::iter::empty()), Ok(vec![Input::Stdin]));
        assert_eq!(
            parse_args(vec![OsString::from("-")].into_iter()),
            Ok(vec![Input::Stdin])
        );
    }

    // ---- strip_line_terminator -----------------------------------------

    #[test]
    fn strip_line_terminator_edge_cases() {
        let cases: &[(&[u8], &[u8], bool)] = &[
            (b"", b"", false),
            (b"\n", b"", true),
            (b"\r\n", b"", true),
            (b"\r", b"\r", false),
            (b"a\r\r\n", b"a\r", true), // only one \r is stripped
            (b"a\n\n", b"a\n", true),   // only the final \n is stripped
            (b"a\nb", b"a\nb", false),
        ];
        for (input, expected, has_newline) in cases {
            assert_eq!(
                strip_line_terminator(input),
                (*expected, *has_newline),
                "input={:?}",
                input
            );
        }
    }

    // ---- write_colored_line --------------------------------------------

    #[test]
    fn write_colored_line_truecolor_exact_output() {
        let mut out = Vec::new();
        let mut index = 0;
        write_colored_line("ab", false, &mut index, true, true, &mut out).unwrap();

        assert_eq!(index, 2);
        assert_eq!(
            out,
            b"\x1b[38;2;128;237;18ma\x1b[0m\x1b[38;2;136;233;13mb\x1b[0m"
        );
    }

    #[test]
    fn write_colored_line_256_exact_output() {
        let mut out = Vec::new();
        let mut index = 0;
        write_colored_line("a", false, &mut index, true, false, &mut out).unwrap();

        assert_eq!(index, 1);
        assert_eq!(out, b"\x1b[38;5;154ma\x1b[0m");
    }

    #[test]
    fn write_colored_line_empty_input() {
        let mut out = Vec::new();
        let mut index = 5;
        write_colored_line("", true, &mut index, true, true, &mut out).unwrap();
        assert_eq!(out, b"\n");
        assert_eq!(index, 5);

        out.clear();
        write_colored_line("", false, &mut index, true, true, &mut out).unwrap();
        assert_eq!(out, b"");
        assert_eq!(index, 5);
    }

    #[test]
    fn write_colored_line_plain_without_newline_and_unicode() {
        let mut out = Vec::new();
        let mut index = 7;
        write_colored_line("ab", false, &mut index, false, false, &mut out).unwrap();
        assert_eq!(out, b"ab");
        assert_eq!(index, 7);

        out.clear();
        write_colored_line("héllo", true, &mut index, false, false, &mut out).unwrap();
        assert_eq!(out, "héllo\n".as_bytes());
        assert_eq!(index, 7);
    }

    #[test]
    fn write_colored_line_counts_chars_not_bytes() {
        let mut out = Vec::new();
        let mut index = 0;
        // Two chars, four bytes: the index must advance by 2.
        write_colored_line("éé", true, &mut index, true, true, &mut out).unwrap();

        assert_eq!(index, 2);
        let output = String::from_utf8(out).unwrap();
        assert_eq!(output.matches("\x1b[0m").count(), 2);
        assert_eq!(output.matches('é').count(), 2);
        assert!(output.ends_with('\n'));
    }

    #[test]
    fn write_colored_line_newline_does_not_consume_an_index() {
        let mut out = Vec::new();
        let mut index = 5;
        write_colored_line("a", true, &mut index, true, false, &mut out).unwrap();
        assert_eq!(index, 6);
    }

    #[test]
    fn write_colored_line_resets_after_every_char() {
        let mut out = Vec::new();
        let mut index = 0;
        write_colored_line("abc", false, &mut index, true, false, &mut out).unwrap();

        let output = String::from_utf8(out).unwrap();
        assert_eq!(output.matches("\x1b[0m").count(), 3);
        assert_eq!(output.matches("\x1b[38;5;").count(), 3);
    }

    #[test]
    fn write_colored_line_propagates_write_errors() {
        let mut index = 0;
        assert!(
            write_colored_line("ab", true, &mut index, false, false, &mut WriteFailWriter).is_err()
        );
        assert!(
            write_colored_line("ab", true, &mut index, true, false, &mut WriteFailWriter).is_err()
        );
    }

    // ---- process_reader ------------------------------------------------

    #[test]
    fn process_reader_empty_input() {
        let mut index = 42;
        assert_eq!(process_bytes(b"", &mut index, false, false), b"");
        assert_eq!(process_bytes(b"", &mut index, true, true), b"");
        assert_eq!(index, 42);
    }

    #[test]
    fn process_reader_plain_multiple_lines() {
        let mut index = 3;
        assert_eq!(
            process_bytes(b"a\nb\nc", &mut index, false, false),
            b"a\nb\nc"
        );
        assert_eq!(index, 3); // plain mode never touches the index
    }

    #[test]
    fn process_reader_colored_advances_index_across_lines() {
        let mut index = 0;
        let out = process_bytes(b"ab\ncd\n", &mut index, true, true);

        assert_eq!(index, 4); // two lines of two chars; newlines don't count
        let output = String::from_utf8(out).unwrap();
        assert_eq!(output.matches("\x1b[0m").count(), 4);
        // The second line starts at seed 2, not back at seed 0.
        assert!(output.contains(&rainbow(2.0, true).paint("c").to_string()));
        assert!(!output.contains(&rainbow(0.0, true).paint("c").to_string()));
    }

    #[test]
    fn process_reader_colored_empty_lines_emit_no_escapes() {
        let mut index = 9;
        assert_eq!(process_bytes(b"\n\n", &mut index, true, false), b"\n\n");
        assert_eq!(index, 9);
    }

    #[test]
    fn process_reader_lossy_at_every_position() {
        let mut index = 0;
        assert_eq!(
            process_bytes(b"\xff\n", &mut index, false, false),
            "\u{FFFD}\n".as_bytes()
        );
        assert_eq!(
            process_bytes(b"a\xffb\n", &mut index, false, false),
            "a\u{FFFD}b\n".as_bytes()
        );
        assert_eq!(
            process_bytes(b"a\n\xfe", &mut index, false, false),
            "a\n\u{FFFD}".as_bytes()
        );
        // Truncated two-byte sequence: replacement char, then the '(' survives.
        assert_eq!(
            process_bytes(b"\xc3(\n", &mut index, false, false),
            "\u{FFFD}(\n".as_bytes()
        );
    }

    #[test]
    fn process_reader_preserves_valid_utf8() {
        let mut index = 0;
        assert_eq!(
            process_bytes("héllo wörld\n".as_bytes(), &mut index, false, false),
            "héllo wörld\n".as_bytes()
        );
    }

    #[test]
    fn process_reader_mixed_line_endings() {
        let mut index = 0;
        assert_eq!(
            process_bytes(b"a\r\nb\nc\r\n", &mut index, false, false),
            b"a\nb\nc\n"
        );
    }

    #[test]
    fn process_reader_cr_only_input_is_one_line() {
        // No `\n` present, so the whole input is a single line and the
        // `\r` bytes are preserved as content.
        let mut index = 0;
        assert_eq!(
            process_bytes(b"one\rtwo\r", &mut index, false, false),
            b"one\rtwo\r"
        );
    }

    #[test]
    fn process_reader_handles_many_lines() {
        // Regression guard for the old recursive stdin reader, which
        // overflowed the stack at ~100k lines.
        let input = "x\n".repeat(100_000);
        let mut index = 0;
        assert_eq!(
            process_bytes(input.as_bytes(), &mut index, false, false).len(),
            200_000
        );
        assert_eq!(index, 0);

        let input = "ab\n".repeat(100);
        let mut index = 0;
        let out = process_bytes(input.as_bytes(), &mut index, true, false);
        assert_eq!(index, 200);
        assert_eq!(
            String::from_utf8(out).unwrap().matches("\x1b[0m").count(),
            200
        );
    }

    #[test]
    fn process_reader_propagates_read_errors() {
        let mut out = Vec::new();
        let mut index = 0;
        let error = process_reader(
            BufReader::new(FailingRead),
            &mut out,
            &mut index,
            false,
            false,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(out.is_empty());
    }

    #[test]
    fn process_reader_propagates_write_and_flush_errors() {
        let mut index = 0;
        assert!(process_reader(
            Cursor::new(b"hi\n".to_vec()),
            &mut WriteFailWriter,
            &mut index,
            false,
            false,
        )
        .is_err());

        let mut index = 0;
        let error = process_reader(
            Cursor::new(b"hi\n".to_vec()),
            &mut FlushFailWriter,
            &mut index,
            false,
            false,
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    }
}
