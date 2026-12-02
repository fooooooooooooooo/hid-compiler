use anyhow::{Context, Result, ensure};
use lopdf::{Document, decode_text_string};

const ATTACHMENT: &str = "HidUsageTables.json";
const MAX_JSON: usize = 8 * 1024 * 1024;

pub fn extract(bytes: &[u8]) -> Result<Vec<u8>> {
  let doc = Document::load_mem(bytes).context("could not parse PDF")?;

  let names = doc.catalog()?.get_deref(b"Names", &doc)?.as_dict()?;

  let root = names.get_deref(b"EmbeddedFiles", &doc)?.as_dict()?;

  let mut pending = vec![root];

  let mut matched = None;

  for _ in 0..1024 {
    let Some(node) = pending.pop() else {
      return matched.with_context(|| format!("missing `{ATTACHMENT}` attachment"));
    };

    if node.has(b"Kids") {
      for kid in node.get_deref(b"Kids", &doc)?.as_array()? {
        pending.push(doc.dereference(kid)?.1.as_dict()?);
      }
    }

    if node.has(b"Names") {
      let (names, remainder) = node.get_deref(b"Names", &doc)?.as_array()?.as_chunks::<2>();
      ensure!(remainder.is_empty(), "invalid PDF attachment name tree");
      for [name, file] in names {
        if decode_text_string(doc.dereference(name)?.1)? != ATTACHMENT {
          continue;
        }

        ensure!(matched.is_none(), "duplicate `{ATTACHMENT}` attachment");

        let file = doc.dereference(file)?.1.as_dict()?;

        let embedded = file.get_deref(b"EF", &doc)?.as_dict()?;

        let key: &[u8] = if embedded.has(b"UF") { b"UF" } else { b"F" };

        let stream = embedded.get_deref(key, &doc)?.as_stream()?;

        matched = Some(stream.get_plain_content_with_limit(MAX_JSON)?);
      }
    }
  }

  anyhow::bail!("attachment name tree exceeds the traversal limit")
}
