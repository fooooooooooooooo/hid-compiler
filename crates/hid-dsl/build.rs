use std::path::Path;

fn main() {
  let source = Path::new("grammar/src");
  println!("cargo:rerun-if-changed={}", source.display());

  cc::Build::new()
    .include(source)
    .file(source.join("parser.c"))
    .file(source.join("scanner.c"))
    .compile("tree-sitter-hid");
}
