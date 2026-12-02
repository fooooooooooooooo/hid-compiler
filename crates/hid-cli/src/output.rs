use std::io::{self, Write};

use clap::ValueEnum;

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum OutputMode {
  /// descriptor bytes
  Binary,
  /// Rust slice constant named `DESCRIPTOR`
  Rust,
  /// C array named `descriptor`
  C,
  /// bracketed list of hexadecimal bytes
  Bracketed,
  /// braced list of hexadecimal bytes
  Braced,
}

impl OutputMode {
  pub(crate) fn write_to(self, output: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let (prefix, suffix, multiline) = match self {
      Self::Binary => return output.write_all(bytes),
      Self::Rust => ("pub const DESCRIPTOR: &[u8] = &[", "];", true),
      Self::C => ("static const uint8_t descriptor[] = {", "};", true),
      Self::Bracketed => ("[", "]", false),
      Self::Braced => ("{", "}", false),
    };

    output.write_all(prefix.as_bytes())?;

    for (index, byte) in bytes.iter().enumerate() {
      let separator = match (multiline, index) {
        (false, 0) => "",
        (true, 0) => "\n  ",
        (true, index) if index.is_multiple_of(16) => ",\n  ",
        _ => ", ",
      };

      write!(output, "{separator}0x{byte:02X}")?;
    }

    if multiline && !bytes.is_empty() {
      output.write_all(b",\n")?;
    }

    writeln!(output, "{suffix}")
  }
}
