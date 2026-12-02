# HID descriptor language

```hid
// single line comments start with //

/*
  multiline comments look like this
  /* and can be nested */
*/

//////////////////////////////////
// collections and variable fields
//////////////////////////////////

// application identifies device function by page and usage
application "Generic Desktop": Mouse {
  // id adds one byte before input payload
  // no_padding disables implicit padding but payload must still align to bytes
  #[id(1), no_padding]
  input {
    // 0x01 is page ID for Generic Desktop
    physical 0x01: Pointer {
      // one value each for X and Y in list order
      // negative logical minimum gives signed values
      // relative makes values deltas
      #[bits(8), logical(-128..=127), relative]
      variable "Generic Desktop": [X, Y];

      // inclusive range selects three buttons
      // pad_to adds five padding bits across all three buttons
      #[bits(1), logical(0..=1), pad_to(8)]
      variable Button: 1..=3;
    }
  }
}

//////////////////////////////////
// array fields and output reports
//////////////////////////////////

application "Generic Desktop": Keyboard {
  // no id means unnumbered report
  input {
    // logical groups fields with optional usage
    logical {
      // six selector slots of eight bits each
      // default logical range maps 1 through 26 to usages in order
      #[bits(8), count(6)]
      array "Keyboard/Keypad": 4..=29;
    }
  }

  // five LED bits followed by three implicit padding bits
  output {
    #[bits(1), logical(0..=1)]
    variable LED: 1..=5;
  }
}

////////////////////////////////////////
// custom usages and advanced attributes
////////////////////////////////////////

// declare custom page before application
// id identifies page or usage and kinds(DV) marks Angle as dynamic value
#[id(0xFF00)]
usage_page r#"My Controls"# {
  #[id(1), kinds(DV)]
  usage Angle;
}

// usage kind codes are case insensitive
//
// - LC             linear control
// - OOC            on off control
// - MC             momentary control
// - OSC            one shot control
// - RTC            retrigger control
// - Sel            selector
// - SV             static value
// - SF             static flag
// - DV             dynamic value
// - DF             dynamic flag
// - BufferedBytes  buffered bytes
// - NAry           named array
// - CA             application collection
// - CL             logical collection
// - CP             physical collection
// - US             usage switch
// - UM             usage modifier

application "Generic Desktop": Joystick {
  feature {
    // physical maps logical values 0 through 7 to 0 through 315 degrees
    // unit code 0x14 means degrees and exponent zero leaves scale unchanged
    // null_state lets values outside logical bounds represent no position
    #[bits(4), logical(0..=7), physical(0..=315), unit(0x14), unit_exponent(0), null_state, pad_to(8)]
    variable "My Controls": Angle;

    // raw uses numeric IDs without catalog lookup
    // pad_to on previous field aligns buffered_bytes to next byte
    #[bits(8), logical(0..=255), buffered_bytes]
    variable raw(0xFF00): 2;

    // legacy_range allows logical bounds wider than four bits
    #[bits(4), logical(0..=255), legacy_range]
    variable raw(0xFF00): 3;
  }
}

/////////////////////////////////////
// padding scopes and usage selectors
/////////////////////////////////////

// file attribute disables implicit padding for all reports (must be at start of file)
#![no_padding]

#[id(0xFF01),]
usage_page _Vendor {
  // kinds accepts multiple codes and attribute order can vary
  #[kinds(cl, UM,), id(1),]
  usage Group;
}

// no_padding can also apply to collections and reports and individual fields
// quoted names support escapes and page names can pair with numeric usage IDs
#[no_padding]
application "Generic\x20Desktop": 2 {
  // raw collection usage skips catalog checks and needs numeric IDs
  application raw(0xFF00): 2 {
    logical _Vendor: Group {
      #[no_padding]
      input {
        physical {
          // binary width and octal count with trailing commas
          // first two values use IDs 1 and 2 and remaining values repeat ID 2
          #[bits(0b1), count(0o4), logical(0..=1), pad_to(8), no_padding,]
          variable raw(0xFF00): [1, 2,];

          // raw ranges also select numeric usages in order
          #[bits(4), logical(0..=15)]
          variable raw(0xFF00): 3..=4;
        }
      }
    }
  }

  // second input block appends to same unnumbered report
  input {
    // explicit array bounds map one value to each selected usage
    #[bits(8), count(1), logical(4..=6)]
    array "Keyboard/Keypad": [4, 5, 6];
  }

  feature {
    // signed physical bounds with digit separators and negative decimal scale
    #[bits(8), logical(0..=255), physical(-1_000..=1_000), unit(0x11), unit_exponent(-2)]
    variable 0xFF01: 1;
  }
}

/////////////////
// exact encoding
/////////////////

// use `exact` to just write a descriptor manually, but without having to write
// all of the bytes by hand

exact {
  // u16 forces two payload bytes even when value fits in u8
  usage_page: u16 = 0x01;
  usage: u8 = 0x05;
  collection application {
    report_id: u8 = 1;

    // minima use unsigned bit patterns for -127 and -180
    usage: u8 = 0x30;
    logical_min: u8 = 0x81;
    logical_max: u8 = 127;
    physical_min: u16 = 0xFF4C;
    physical_max: u16 = 180;

    // report_size sets bits per element rather than item payload width
    unit: u32 = 0x14;
    unit_exponent: u8 = 0;
    report_size: u8 = 8;
    report_count: u8 = 1;
    input: u8 = 0x02;

    // local usage range selects two LEDs for next output item
    usage_page: u8 = 0x08;
    usage_min: u8 = 1;
    usage_max: u8 = 2;
    logical_min: u8 = 0;
    logical_max: u8 = 1;
    physical_min: u8 = 0;
    physical_max: u8 = 0;
    unit: u8 = 0;
    report_size: u8 = 1;
    report_count: u8 = 2;
    output: u8 = 0x02;

    // exact adds no padding so this output item supplies six padding bits
    report_size: u8 = 6;
    report_count: u8 = 1;
    output: u8 = 0x03;

    // feature takes raw main item flags like input and output
    usage_page: u16 = 0xFF00;
    usage: u8 = 1;
    logical_max: u8 = 255;
    report_size: u8 = 8;
    feature: u8 = 0x02;
  }
}

///////////////////////////
// exact collection nesting
///////////////////////////

// exact collections can be empty
exact {
  usage_page: u8 = 0x01;
  usage: u8 = 0x02;
  collection application {
    collection logical {
      usage: u8 = 0x01;
      collection physical {}
    }
  }
}
```
