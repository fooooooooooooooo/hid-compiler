# Development

## Installing CLI from source

```sh
cargo install --path crates/hid-cli
```

## Regenerate HID Usage Tables

Replace `PDF` with a path to the [HID Usage Tables](https://usb.org/document-library/hid-usage-tables-17)

```sh
cargo run --manifest-path tools/hut-gen/Cargo.toml --example hid-hut-gen -- PDF
```
