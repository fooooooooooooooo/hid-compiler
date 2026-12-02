use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;

use crate::output::OutputMode;

mod output;

#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), about = "compile HID descriptors", version)]
struct Cli {
  #[arg(value_name = "INPUT", help = "source descriptor (.hid, .wara, .toml, or .json)")]
  input: PathBuf,
  #[arg(
    short,
    long,
    value_name = "FILE",
    help = "write to `FILE` instead of `INPUT.bin`; use `-` for stdout"
  )]
  output: Option<PathBuf>,
  #[arg(long, value_enum, default_value_t = OutputMode::Binary, help = "output format")]
  mode: OutputMode,
}

fn main() -> Result<()> {
  let Cli { input, output, mode } = Cli::parse();

  const MAX_BYTES: u64 = 4 * 1024 * 1024;

  let metadata = input.metadata().with_context(|| format!("cannot read metadata for `{}`", input.display()))?;

  ensure!(metadata.is_file(), "input `{}` is not a regular file", input.display());

  let file = fs::File::open(&input).with_context(|| format!("cannot open `{}`", input.display()))?;

  let mut text = Vec::new();

  file
    .take(MAX_BYTES + 1)
    .read_to_end(&mut text)
    .with_context(|| format!("cannot read `{}`", input.display()))?;

  ensure!(text.len() as u64 <= MAX_BYTES, "descriptor exceeds the 4 MiB input limit");

  let text = std::str::from_utf8(&text).context("descriptor is not UTF-8")?;

  let input_format = input.extension().and_then(|extension| extension.to_str()).map(str::to_ascii_lowercase);

  let descriptor = match input_format.as_deref() {
    Some("hid") => hid_dsl::parse(text).map_err(|diagnostics| diagnostic_error(&input, &diagnostics))?,
    Some("wara" | "toml") => {
      hid_waratah::parse_toml(text).with_context(|| format!("invalid Waratah input `{}`", input.display()))?
    },
    Some("json") => {
      hid_waratah::parse_json(text).with_context(|| format!("invalid Waratah input `{}`", input.display()))?
    },
    _ => bail!("source file must have a `.hid`, `.wara`, `.toml`, or `.json` extension"),
  };

  let output = output.unwrap_or_else(|| input.with_extension("bin"));

  if output.as_os_str() == "-" {
    let mut stdout = io::stdout().lock();
    mode.write_to(&mut stdout, descriptor.as_bytes())?;
    stdout.flush()?;
  } else {
    ensure!(
      output != input && output.canonicalize().ok().zip(input.canonicalize().ok()).is_none_or(|(out, src)| out != src),
      "refusing to overwrite source descriptor"
    );
    let dir = output.parent().filter(|path| !path.as_os_str().is_empty()).unwrap_or(Path::new("."));

    let pending = tempfile::NamedTempFile::new_in(dir)
      .with_context(|| format!("cannot open temporary output in `{}`", dir.display()))?;
    let mut writer = io::BufWriter::new(pending);

    mode.write_to(&mut writer, descriptor.as_bytes())?;

    writer
      .into_inner()?
      .persist(&output)
      .with_context(|| format!("cannot write `{}`", output.display()))?;
  }

  Ok(())
}

fn diagnostic_error(input: &Path, diagnostics: &[hid_dsl::Diagnostic]) -> anyhow::Error {
  let messages: Vec<_> = diagnostics
    .iter()
    .map(|d| format!("{}:{}: {} ({})", input.display(), d.span.start, d.message, d.code))
    .collect();

  anyhow::anyhow!("{}", messages.join("\n"))
}
