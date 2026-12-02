use std::fmt;
use std::marker::PhantomData;

use ::serde::de::{self, Deserialize, DeserializeOwned, DeserializeSeed, Deserializer, MapAccess, Visitor};
use serde_spanned::Spanned;

pub fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
  T::deserialize(d).map(Some)
}

#[derive(Debug)]
pub struct Fixed<T, const N: usize>(pub [T; N]);

impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for Fixed<T, N> {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    // unlike tuple deserialization, this rejects trailing elements on every backend
    let values = Vec::<T>::deserialize(d)?;
    values
      .try_into()
      .map(Self)
      .map_err(|values: Vec<T>| de::Error::custom(format!("expected {N} array elements, got {}", values.len())))
  }
}

#[derive(Debug)]
pub struct Float(pub f64);

impl<'de> Deserialize<'de> for Float {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    struct FloatVisitor;

    impl Visitor<'_> for FloatVisitor {
      type Value = Float;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a floating-point number")
      }

      fn visit_f64<E: de::Error>(self, value: f64) -> Result<Float, E> {
        Ok(Float(value))
      }
    }

    d.deserialize_any(FloatVisitor)
  }
}

pub fn spanned_group<'de, A: MapAccess<'de>, T: Deserialize<'de>, E, const TOML: bool>(
  map: &mut A,
  output: &mut Vec<(usize, E)>,
  tag: impl Fn(T) -> E,
) -> Result<(), A::Error> {
  if TOML {
    let items: Vec<Spanned<T>> = map.next_value()?;

    output.extend(items.into_iter().map(|item| (item.span().start, tag(item.into_inner()))));
  } else {
    let items: Vec<T> = map.next_value()?;

    output.extend(items.into_iter().map(|item| (0, tag(item))));
  }

  Ok(())
}

pub trait Section: Sized {
  const NAMES: &'static [&'static str];

  fn read_group<'de, A: MapAccess<'de>, const TOML: bool>(
    key: &str,
    map: &mut A,
    output: &mut Vec<(usize, Self)>,
  ) -> Result<(), A::Error>;

  fn read_item<'de, A: MapAccess<'de>>(key: &str, map: &mut A) -> Result<Self, A::Error>;
}

#[derive(Debug)]
pub struct SectionItem<T>(pub T);

impl<'de, T: Section> Deserialize<'de> for SectionItem<T> {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    struct ItemVisitor<T>(PhantomData<T>);

    impl<'de, T: Section> Visitor<'de> for ItemVisitor<T> {
      type Value = SectionItem<T>;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a single-key section object")
      }

      fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let key = map.next_key::<String>()?.ok_or_else(|| de::Error::invalid_length(0, &self))?;

        let key = canonical(&key, T::NAMES).ok_or_else(|| de::Error::unknown_field(&key, T::NAMES))?;

        let item = T::read_item(key, &mut map)?;

        if map.next_key::<de::IgnoredAny>()?.is_some() {
          return Err(de::Error::invalid_length(2, &self));
        }

        Ok(SectionItem(item))
      }
    }

    d.deserialize_map(ItemVisitor(PhantomData))
  }
}

#[derive(Debug)]
pub struct Row<T, E, const TOML: bool> {
  pub fields: T,
  pub items: Vec<E>,
}

impl<'de, T: DeserializeOwned, E: Section, const TOML: bool> Deserialize<'de> for Row<T, E, TOML> {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    struct RowVisitor<T, E, const TOML: bool>(PhantomData<(T, E)>);

    impl<'de, T: DeserializeOwned, E: Section, const TOML: bool> Visitor<'de> for RowVisitor<T, E, TOML> {
      type Value = Row<T, E, TOML>;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a section object")
      }

      fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut groups = Groups::<E, TOML>::default();

        let fields = T::deserialize(FieldsDeserializer {
          map: &mut map,
          groups: &mut groups,
        })?;

        if TOML {
          // recover source order because TOML groups repeated tables under one key
          groups.ordered.sort_by_key(|&(offset, _)| offset);
        }

        let items = groups.ordered.into_iter().map(|(_, item)| item).collect();

        Ok(Row { fields, items })
      }
    }

    d.deserialize_map(RowVisitor(PhantomData))
  }
}

#[derive(Debug)]
pub struct Cased<T>(pub T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Cased<T> {
  fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
    struct CasedVisitor<T>(PhantomData<T>);

    impl<'de, T: DeserializeOwned> Visitor<'de> for CasedVisitor<T> {
      type Value = Cased<T>;

      fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a section object")
      }

      fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        T::deserialize(FieldsDeserializer {
          map: &mut map,
          groups: &mut NoGroups,
        })
        .map(Cased)
      }
    }

    d.deserialize_map(CasedVisitor(PhantomData))
  }
}

fn canonical(key: &str, names: &'static [&'static str]) -> Option<&'static str> {
  names.iter().copied().find(|name| name.eq_ignore_ascii_case(key))
}

struct FieldsDeserializer<'a, A, G> {
  map: &'a mut A,
  groups: &'a mut G,
}

impl<'de, A: MapAccess<'de>, G: GroupReader> Deserializer<'de> for FieldsDeserializer<'_, A, G> {
  type Error = A::Error;

  ::serde::forward_to_deserialize_any! {
    bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 char str string bytes byte_buf option unit
    unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any
  }

  fn deserialize_struct<V: Visitor<'de>>(
    self,
    _name: &'static str,
    fields: &'static [&'static str],
    visitor: V,
  ) -> Result<V::Value, Self::Error> {
    visitor.visit_map(FieldsAccess {
      map: self.map,
      groups: self.groups,
      fields,
    })
  }

  fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
    self.deserialize_struct("", &[], visitor)
  }
}

struct FieldsAccess<'a, A, G> {
  map: &'a mut A,
  groups: &'a mut G,
  fields: &'static [&'static str],
}

impl<'de, A: MapAccess<'de>, G: GroupReader> MapAccess<'de> for FieldsAccess<'_, A, G> {
  type Error = A::Error;

  fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Self::Error> {
    while let Some(key) = self.map.next_key::<String>()? {
      if !self.groups.read(&key, self.map)? {
        // only declared scalar keys are case folded; the derive checks duplicate and unknown fields
        let key = canonical(&key, self.fields).unwrap_or(&key);
        return seed.deserialize(de::value::StrDeserializer::new(key)).map(Some);
      }
    }

    Ok(None)
  }

  fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Self::Error> {
    self.map.next_value_seed(seed)
  }
}

trait GroupReader {
  fn read<'de, A: MapAccess<'de>>(&mut self, key: &str, map: &mut A) -> Result<bool, A::Error>;
}

struct NoGroups;

impl GroupReader for NoGroups {
  fn read<'de, A: MapAccess<'de>>(&mut self, _key: &str, _map: &mut A) -> Result<bool, A::Error> {
    Ok(false)
  }
}

struct Groups<E, const TOML: bool> {
  ordered: Vec<(usize, E)>,
  seen: Vec<&'static str>,
  items: bool,
}

impl<E, const TOML: bool> Default for Groups<E, TOML> {
  fn default() -> Self {
    Self {
      ordered: Vec::new(),
      seen: Vec::new(),
      items: false,
    }
  }
}

impl<E: Section, const TOML: bool> GroupReader for Groups<E, TOML> {
  fn read<'de, A: MapAccess<'de>>(&mut self, key: &str, map: &mut A) -> Result<bool, A::Error> {
    const MIXED: &str = "cannot combine `items` with grouped sections";

    if !TOML && key.eq_ignore_ascii_case("items") {
      if self.items {
        return Err(de::Error::duplicate_field("items"));
      }

      if !self.seen.is_empty() {
        return Err(de::Error::custom(MIXED));
      }

      self.items = true;

      let items: Vec<SectionItem<E>> = map.next_value()?;
      self.ordered.extend(items.into_iter().map(|SectionItem(item)| (0, item)));
    } else if let Some(key) = canonical(key, E::NAMES) {
      if !TOML {
        if self.items {
          return Err(de::Error::custom(MIXED));
        }

        if self.seen.contains(&key) {
          return Err(de::Error::duplicate_field(key));
        }

        self.seen.push(key);
      }

      E::read_group::<A, TOML>(key, map, &mut self.ordered)?;
    } else {
      return Ok(false);
    }

    Ok(true)
  }
}
