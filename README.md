# HID

## CLI Usage

```sh
hidc INPUT [--mode binary|rust|c|bracketed|braced] [-o FILE (- for stdout)]
```

Mode options:

- `binary`: raw bytes (default)
- `rust`: `pub const DESCRIPTOR: &[u8] = &[...];`
- `c`: `static const uint8_t descriptor[] = { ... };` (include `<stdint.h>` before using it)
- `bracketed`: `[0x05, 0x01]`
- `braced`: `{0x05, 0x01}`

## Language

[Reference](./LANGUAGE.md)
