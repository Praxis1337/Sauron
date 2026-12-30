//! What notifications and players send over the bus, read leanly.
//!
//! The bus library reads a variant into a `Value`, and turns every byte of
//! a byte array in it into a `Value` of its own: about 150 bytes for each
//! byte sent. A 2048x2048 picture (16 MB) would take GBs before Sauron
//! could look at its size, and a failed allocation aborts the whole app.
//! So a dictionary of variants (`a{sv}`, a notification's hints, a GTK
//! notification's fields, a player's properties) is read here entry by
//! entry: pictures as plain bytes, the few values Sauron reads as `Value`s
//! (at most `VALUES_MOST` of them), and everything else is stepped over
//! without being kept.
//!
//! Bytes are borrowed from the message, which is already whole in memory,
//! and copied only when they're no larger than a picture Sauron reads; a
//! larger picture or icon is left out and the notification still shows.
//!
//! Only std, serde, serde_bytes and zvariant are used here (and the
//! picture size limits).
use super::super::picture::{fits, FILE_MOST, PIXELS_MOST};
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::{cell::Cell, collections::HashMap, fmt};
use zbus::zvariant::{
    Array, Dict, ObjectPath, OwnedValue, Signature, StructureBuilder, Type, Value,
};

/// How many `Value`s one dictionary's kept entries may hold, all told: a
/// title, a few flags, a GTK notification's buttons, a track's details.
/// Past it an entry is left out, so its memory stays small whatever the
/// sender puts in.
pub(in crate::app::desktop_clock) const VALUES_MOST: usize = 4096;

/// An `image-data` hint, `(iiibiiay)`: width, height, bytes per row,
/// whether it has alpha, bits per sample, channels, then the pixels.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app::desktop_clock) struct ImageData {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub alpha: bool,
    pub bits: i32,
    pub channels: i32,
    pub data: Vec<u8>,
}

/// The signature of an `image-data` hint.
const IMAGE_DATA: &str = "(iiibiiay)";

/// A GTK app's icon, a serialized `GIcon` `(sv)`: a file's URI or path, or
/// the file's bytes. Any other (a themed icon's names) isn't kept.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app::desktop_clock) enum GIcon {
    File(String),
    Bytes(Vec<u8>),
}

/// The signature of a dictionary of variants, `a{sv}`.
pub(in crate::app::desktop_clock) const FIELDS: &Signature =
    &Signature::static_dict(&Signature::Str, &Signature::Variant);

/// How an entry of a dictionary is read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::desktop_clock) enum Kind {
    /// As a `Value`, within the dictionary's allowance.
    Value,
    /// As an `image-data` picture.
    Image,
    /// As a GTK icon.
    Icon,
    /// Stepped over.
    Skip,
}

/// The entries of an `a{sv}` worth keeping.
#[derive(Debug, Default, PartialEq)]
pub(in crate::app::desktop_clock) struct Fields {
    pub values: HashMap<String, OwnedValue>,
    pub images: HashMap<String, ImageData>,
    pub icons: HashMap<String, GIcon>,
}

/// Read an `a{sv}`, each entry as `kind` says for its key.
pub(in crate::app::desktop_clock) fn fields<'de, D: Deserializer<'de>>(
    d: D,
    kind: fn(&str) -> Kind,
) -> Result<Fields, D::Error> {
    d.deserialize_map(FieldsVisitor(kind))
}

struct FieldsVisitor(fn(&str) -> Kind);

impl<'de> Visitor<'de> for FieldsVisitor {
    type Value = Fields;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a dictionary of variants")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
        let left = Cell::new(VALUES_MOST);
        let mut out = Fields::default();
        while let Some(key) = map.next_key::<String>()? {
            match (self.0)(&key) {
                Kind::Skip => map.next_value_seed(Skip("v"))?,
                Kind::Value => {
                    let v = map.next_value_seed(Lean {
                        sig: "v",
                        wrap: false,
                        left: &left,
                    })?;
                    if let Some(v) = v.and_then(|v| OwnedValue::try_from(v).ok()) {
                        out.values.insert(key, v);
                    }
                }
                Kind::Image => {
                    if let Some(i) = map.next_value_seed(ImageSeed)? {
                        out.images.insert(key, i);
                    }
                }
                Kind::Icon => {
                    if let Some(i) = map.next_value_seed(IconSeed)? {
                        out.icons.insert(key, i);
                    }
                }
            }
        }
        Ok(out)
    }
}

/// One variant (`v`), read as a `Value` within the usual allowance: None
/// when it holds more than that.
#[derive(Debug, PartialEq)]
pub(in crate::app::desktop_clock) struct SmallValue(pub Option<OwnedValue>);

impl Type for SmallValue {
    const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'de> serde::Deserialize<'de> for SmallValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let left = Cell::new(VALUES_MOST);
        let v = Lean {
            sig: "v",
            wrap: false,
            left: &left,
        }
        .deserialize(d)?;
        Ok(Self(v.and_then(|v| OwnedValue::try_from(v).ok())))
    }
}

/// A list of strings (`as`), stepped over: a Notify call's actions, which
/// only its server runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app::desktop_clock) struct SkippedStrings;

impl Type for SkippedStrings {
    const SIGNATURE: &'static Signature = &Signature::static_array(&Signature::Str);
}

impl<'de> serde::Deserialize<'de> for SkippedStrings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Skip("as").deserialize(d).map(|_| Self)
    }
}

/// The length of the first complete type in a signature: "a{sv}i" is 5.
/// None when it doesn't start with a whole, well-formed type: brackets
/// must match, a struct holds at least one field, and a dictionary entry
/// only comes in a list, with a basic key and one value.
fn first_len(sig: &[u8]) -> Option<usize> {
    match *sig.first()? {
        b'a' if sig.get(1) == Some(&b'{') => {
            let key = *sig.get(2)?;
            if !BASIC.contains(&key) {
                return None;
            }
            let value = first_len(&sig[3..])?;
            (sig.get(3 + value) == Some(&b'}')).then_some(4 + value)
        }
        b'a' => Some(1 + first_len(&sig[1..])?),
        b'(' => {
            let mut at = 1;
            while *sig.get(at)? != b')' {
                at += first_len(&sig[at..])?;
            }
            // "()" holds nothing: no such type.
            (at > 1).then_some(at + 1)
        }
        c if BASIC.contains(&c) || c == b'v' => Some(1),
        _ => None,
    }
}

/// The types that hold one plain value (`h` a file descriptor).
const BASIC: &[u8] = b"ybnqiuxtdsogh";

/// Whether `sig` is exactly one complete type. The signature a variant
/// carries comes from the sender: one that holds more than one ("a(i)i")
/// would have a reader step over less than the bus library reads, and a
/// list of such structs would then never end.
fn one_type(sig: &str) -> bool {
    first_len(sig.as_bytes()) == Some(sig.len())
}

/// A struct's fields' signatures: "(sv)" gives "s" and "v". None unless
/// the fields make up the whole of it.
fn struct_fields(sig: &str) -> Option<Vec<&str>> {
    let mut rest = sig.strip_prefix('(')?.strip_suffix(')')?;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let n = first_len(rest.as_bytes())?;
        out.push(&rest[..n]);
        rest = &rest[n..];
    }
    (!out.is_empty()).then_some(out)
}

/// A dictionary's key and value signatures: "a{sv}" gives "s" and "v".
fn dict_parts(sig: &str) -> Option<(&str, &str)> {
    let inner = sig.strip_prefix("a{")?.strip_suffix('}')?;
    let key = inner.get(..1)?;
    let value = inner.get(1..)?;
    one_type(value).then_some((key, value))
}

/// A struct's fields, or the error for a signature that isn't one.
fn fields_of<E: de::Error>(sig: &str) -> Result<Vec<&str>, E> {
    struct_fields(sig).ok_or_else(|| E::custom("not a struct"))
}

/// Steps over one value of signature `.0`, keeping nothing. (serde's
/// `IgnoredAny` can't be trusted with it: the bus library never says a
/// struct has ended, and reads a variant's signature as text only when
/// asked for text, so a reader must know the signature to step over it.)
struct Skip<'a>(&'a str);

impl<'de> DeserializeSeed<'de> for Skip<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        if self.0 == "ay" {
            // At once, without a step per byte.
            return d.deserialize_bytes(IgnoredAny).map(drop);
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Skip<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a value of type {}", self.0)
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i16<E>(self, _: i16) -> Result<(), E> {
        Ok(())
    }
    fn visit_i32<E>(self, _: i32) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u8<E>(self, _: u8) -> Result<(), E> {
        Ok(())
    }
    fn visit_u16<E>(self, _: u16) -> Result<(), E> {
        Ok(())
    }
    fn visit_u32<E>(self, _: u32) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_bytes<E>(self, _: &[u8]) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<(), S::Error> {
        match self.0.as_bytes().first() {
            Some(b'v') => {
                let inner = variant_sig(&mut seq)?;
                seq.next_element_seed(Skip(&inner))?;
            }
            Some(b'(') => {
                for f in fields_of(self.0)? {
                    seq.next_element_seed(Skip(f))?;
                }
            }
            _ => while seq.next_element_seed(Skip(&self.0[1..]))?.is_some() {},
        }
        Ok(())
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let (k, v) = dict_parts(self.0).ok_or_else(|| de::Error::custom("not a dictionary"))?;
        while map.next_key_seed(Skip(k))?.is_some() {
            map.next_value_seed(Skip(v))?;
        }
        Ok(())
    }
}

/// The next element of a sequence, which must be there.
fn next<'de, T: serde::Deserialize<'de>, S: SeqAccess<'de>>(seq: &mut S) -> Result<T, S::Error> {
    seq.next_element()?
        .ok_or_else(|| de::Error::custom("a value is missing"))
}

/// A variant's signature, the first part of a variant. An `Err` unless
/// it is exactly one complete type (see `one_type`).
fn variant_sig<'de, S: SeqAccess<'de>>(seq: &mut S) -> Result<String, S::Error> {
    let sig: String = next(seq)?;
    if !one_type(&sig) {
        return Err(de::Error::custom("a variant's signature isn't one type"));
    }
    Ok(sig)
}

/// A signature the bus library can use, from its text.
fn signature<E: de::Error>(sig: &str) -> Result<Signature, E> {
    Signature::try_from(sig).map_err(E::custom)
}

/// How many characters of a kept list's or dictionary's signature count as
/// one more `Value`: those apps really send are shorter.
const SIGNATURE_PER_VALUE: usize = 16;

/// Whether a value of this signature can be kept as a `Value` (file
/// descriptors aren't).
fn keepable(sig: &str) -> bool {
    sig.chars()
        .next()
        .is_some_and(|c| "ybnqiuxtdsogva(".contains(c))
}

/// Reads one value of signature `sig` as a `Value`, taking one from `left`
/// for each `Value` made. None when `left` runs out (what was made for it
/// is given back), or for a type it doesn't keep. A list or a struct is
/// whole or none; a dictionary leaves out the entries it can't keep.
/// `wrap`: a variant inside another value stays a `Value::Value`, as the
/// bus library reads it.
struct Lean<'a> {
    sig: &'a str,
    wrap: bool,
    left: &'a Cell<usize>,
}

impl Lean<'_> {
    /// One more `Value`, if there's room for it.
    fn take(&self) -> bool {
        let n = self.left.get();
        self.left.set(n.saturating_sub(1));
        n > 0
    }

    /// Room for a list's or a dictionary's own signature. Each one made
    /// holds a copy of it, a few dozen bytes for each character: a long one
    /// counts as more `Value`s, or thousands of empty lists of a wide
    /// struct would take many MB.
    fn take_signature(&self) -> bool {
        let (n, cost) = (self.left.get(), self.sig.len() / SIGNATURE_PER_VALUE);
        self.left.set(n.saturating_sub(cost));
        n >= cost
    }

    fn keep(&self, v: Value<'static>) -> Option<Value<'static>> {
        self.take().then_some(v)
    }

    fn inner<'b>(&'b self, sig: &'b str) -> Lean<'b> {
        Lean {
            sig,
            wrap: true,
            left: self.left,
        }
    }
}

impl<'de> DeserializeSeed<'de> for Lean<'_> {
    type Value = Option<Value<'static>>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        if !keepable(self.sig) {
            return Skip(self.sig).deserialize(d).map(|_| None);
        }
        if self.sig == "ay" {
            return d.deserialize_bytes(self);
        }
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Lean<'_> {
    type Value = Option<Value<'static>>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "a value of type {}", self.sig)
    }

    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_i16<E>(self, v: i16) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_i32<E>(self, v: i32) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_u8<E>(self, v: u8) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_u16<E>(self, v: u16) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_u32<E>(self, v: u32) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
        Ok(self.keep(v.into()))
    }

    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        let v = v.to_owned();
        let v = match self.sig {
            "o" => ObjectPath::try_from(v).ok().map(Value::from),
            "g" => Signature::try_from(v.as_str()).ok().map(Value::from),
            _ => Some(Value::from(v)),
        };
        Ok(v.and_then(|v| self.keep(v)))
    }

    /// A byte list, read at once: kept as a list of `Value`s only when it
    /// fits in what's left.
    fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> {
        let n = self.left.get();
        if v.len() >= n {
            return Ok(None);
        }
        self.left.set(n - v.len());
        let mut list = Array::new(&Signature::U8);
        for b in v {
            let _ = list.append(Value::U8(*b));
        }
        Ok(self.keep(Value::Array(list)))
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
        let start = self.left.get();
        let made = match self.sig.as_bytes().first() {
            Some(b'v') => {
                let sig = variant_sig(&mut seq)?;
                let v = seq.next_element_seed(self.inner(&sig))?.flatten();
                match v {
                    Some(v) if self.wrap => self.keep(Value::Value(Box::new(v))),
                    v => v,
                }
            }
            Some(b'(') => {
                let mut fields = Some(StructureBuilder::new());
                for f in fields_of(self.sig)? {
                    match seq.next_element_seed(self.inner(f))?.flatten() {
                        Some(v) => fields = fields.map(|b| b.append_field(v)),
                        None => fields = None,
                    }
                }
                fields
                    .and_then(|b| b.build().ok())
                    .and_then(|s| self.keep(Value::Structure(s)))
            }
            _ => {
                let elem = &self.sig[1..];
                let mut list = match self.take_signature() {
                    true => Some(Array::new(&signature(elem)?)),
                    false => None,
                };
                while let Some(v) = seq.next_element_seed(self.inner(elem))? {
                    let added = match (v, list.as_mut()) {
                        (Some(v), Some(l)) => l.append(v).is_ok(),
                        _ => false,
                    };
                    if !added {
                        list = None;
                    }
                }
                list.and_then(|l| self.keep(Value::Array(l)))
            }
        };
        if made.is_none() {
            // What was made for it is dropped: room for the rest.
            self.left.set(start);
        }
        Ok(made)
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let (k, v) = dict_parts(self.sig).ok_or_else(|| de::Error::custom("not a dictionary"))?;
        let start = self.left.get();
        let room = self.take_signature();
        let mut dict = Dict::new(&signature(k)?, &signature(v)?);
        loop {
            let before = self.left.get();
            let Some(key) = map.next_key_seed(self.inner(k))? else {
                break;
            };
            let value = map.next_value_seed(self.inner(v))?;
            let added = match (key, value) {
                (Some(key), Some(value)) => dict.append(key, value).is_ok(),
                _ => false,
            };
            if !added {
                // Left out: room for the rest.
                self.left.set(before);
            }
        }
        let made = if room {
            self.keep(Value::Dict(dict))
        } else {
            None
        };
        if made.is_none() {
            self.left.set(start);
        }
        Ok(made)
    }
}

/// Reads an `image-data` hint, a variant: its pixels as plain bytes. None
/// for a variant holding anything else.
struct ImageSeed;

impl<'de> DeserializeSeed<'de> for ImageSeed {
    type Value = Option<ImageData>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ImageSeed {
    type Value = Option<ImageData>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a variant")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
        let sig = variant_sig(&mut seq)?;
        match sig.as_str() {
            IMAGE_DATA => {
                let (width, height, stride, alpha, bits, channels, data): (
                    i32,
                    i32,
                    i32,
                    bool,
                    i32,
                    i32,
                    &'de serde_bytes::Bytes,
                ) = next(&mut seq)?;
                // Larger than any picture read: not copied, and another
                // picture the notification names stands in.
                if data.len() > PIXELS_MOST || !fits(width, height) {
                    return Ok(None);
                }
                Ok(Some(ImageData {
                    width,
                    height,
                    stride,
                    alpha,
                    bits,
                    channels,
                    data: data.to_vec(),
                }))
            }
            "v" => Ok(seq.next_element_seed(ImageSeed)?.flatten()),
            _ => seq.next_element_seed(Skip(&sig)).map(|_| None),
        }
    }
}

/// Reads a GTK icon, a variant holding `(sv)`.
struct IconSeed;

impl<'de> DeserializeSeed<'de> for IconSeed {
    type Value = Option<GIcon>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for IconSeed {
    type Value = Option<GIcon>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a variant")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
        let sig = variant_sig(&mut seq)?;
        match sig.as_str() {
            "(sv)" => Ok(seq.next_element_seed(IconParts)?.flatten()),
            "v" => Ok(seq.next_element_seed(IconSeed)?.flatten()),
            _ => seq.next_element_seed(Skip(&sig)).map(|_| None),
        }
    }
}

/// A serialized `GIcon`'s two parts: its kind, and a variant with what
/// it holds.
struct IconParts;

impl<'de> DeserializeSeed<'de> for IconParts {
    type Value = Option<GIcon>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for IconParts {
    type Value = Option<GIcon>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a GIcon, (sv)")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
        let kind: String = next(&mut seq)?;
        let held = seq.next_element_seed(IconHeld)?.flatten();
        Ok(match (kind.as_str(), held) {
            ("file", Some(Held::Text(uri))) => Some(GIcon::File(uri)),
            ("bytes", Some(Held::Bytes(b))) => Some(GIcon::Bytes(b)),
            _ => None,
        })
    }
}

/// What a `GIcon`'s variant holds: text (a file's URI) or bytes.
enum Held {
    Text(String),
    Bytes(Vec<u8>),
}

struct IconHeld;

impl<'de> DeserializeSeed<'de> for IconHeld {
    type Value = Option<Held>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for IconHeld {
    type Value = Option<Held>;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a variant")
    }

    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
        let sig = variant_sig(&mut seq)?;
        match sig.as_str() {
            "s" => Ok(Some(Held::Text(next(&mut seq)?))),
            "ay" => {
                let b: &'de serde_bytes::Bytes = next(&mut seq)?;
                // Larger than any image file read: not copied.
                Ok((b.len() as u64 <= FILE_MOST).then(|| Held::Bytes(b.to_vec())))
            }
            "v" => Ok(seq.next_element_seed(IconHeld)?.flatten()),
            _ => seq.next_element_seed(Skip(&sig)).map(|_| None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{DynamicType, StructureBuilder};

    /// Every entry by its name: "img…" a picture, "icon…" an icon, "skip…"
    /// stepped over, the rest values.
    fn by_name(key: &str) -> Kind {
        match key {
            k if k.starts_with("img") => Kind::Image,
            k if k.starts_with("icon") => Kind::Icon,
            k if k.starts_with("skip") => Kind::Skip,
            _ => Kind::Value,
        }
    }

    struct All(Fields);

    impl Type for All {
        const SIGNATURE: &'static Signature = FIELDS;
    }

    impl<'de> serde::Deserialize<'de> for All {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            fields(d, by_name).map(Self)
        }
    }

    /// A message carrying `body`, as the bus would hand it over.
    fn message<B: serde::Serialize + DynamicType>(body: &B) -> zbus::Message {
        zbus::Message::method_call("/a", "B")
            .unwrap()
            .build(body)
            .unwrap()
    }

    /// `entries`, an `a{sv}` followed by a number (so a value read wrong
    /// shows), read leanly.
    fn read(entries: Vec<(&str, Value<'static>)>) -> Fields {
        let map: HashMap<&str, Value> = entries.into_iter().collect();
        let msg = message(&(map, 7u32));
        let (All(f), after) = msg.body().deserialize::<(All, u32)>().unwrap();
        assert_eq!(after, 7, "everything was stepped over exactly");
        f
    }

    fn strings(list: &[&str]) -> Value<'static> {
        let mut a = Array::new(&Signature::Str);
        for s in list {
            a.append(Value::from(s.to_string())).unwrap();
        }
        Value::Array(a)
    }

    #[test]
    fn small_values_read_as_the_bus_library_reads_them() {
        let meta = || {
            let mut meta: HashMap<&str, Value> = HashMap::new();
            meta.insert("xesam:title", Value::from("Song"));
            meta.insert("xesam:artist", strings(&["A", "B"]));
            meta.insert("mpris:length", Value::from(5i64));
            meta
        };
        let entries = || {
            vec![
                ("title", Value::from("Hello")),
                ("transient", Value::from(true)),
                ("urgency", Value::U8(2)),
                ("nested", Value::Value(Box::new(Value::from(5u32)))),
                ("path", Value::from(ObjectPath::try_from("/a/b").unwrap())),
                ("artists", strings(&["x", "y"])),
                ("meta", Value::from(meta())),
                (
                    "pair",
                    Value::Structure(
                        StructureBuilder::new()
                            .add_field("x".to_owned())
                            .add_field(-3i64)
                            .build()
                            .unwrap(),
                    ),
                ),
                ("small-bytes", Value::from(vec![1u8, 2, 3])),
            ]
        };
        let lean = read(entries());
        let map: HashMap<&str, Value> = entries().into_iter().collect();
        let msg = message(&(map,));
        let (full,) = msg
            .body()
            .deserialize::<(HashMap<String, OwnedValue>,)>()
            .unwrap();
        assert_eq!(lean.values, full);
        assert!(lean.images.is_empty() && lean.icons.is_empty());
    }

    #[test]
    fn large_byte_lists_are_stepped_over_not_kept() {
        // Larger than the allowance; the memory a large one would take is
        // measured outside the tests (making it as `Value`s here would
        // take the very memory this avoids).
        let big = vec![7u8; 64 << 10];
        let pair = Value::Structure(
            StructureBuilder::new()
                .add_field(1i32)
                .add_field(big.clone())
                .build()
                .unwrap(),
        );
        let f = read(vec![
            ("skip-bytes", Value::from(big.clone())),
            ("skip-pair", pair.try_clone().unwrap()),
            (
                "skip-nested",
                Value::Value(Box::new(pair.try_clone().unwrap())),
            ),
            ("bytes", Value::from(big.clone())),
            ("pair", pair),
            ("title", Value::from("still read")),
        ]);
        // Too large to keep as values: left out, and the rest still read.
        assert_eq!(f.values.len(), 1);
        assert_eq!(*f.values["title"], Value::from("still read"));
        // Inside a dictionary, only the large entry is left out.
        let mut meta: HashMap<&str, Value> = HashMap::new();
        meta.insert("art", Value::from(big));
        meta.insert("title", Value::from("Song"));
        let f = read(vec![("meta", Value::from(meta))]);
        let meta =
            HashMap::<String, OwnedValue>::try_from(f.values["meta"].try_clone().unwrap()).unwrap();
        assert_eq!(meta.len(), 1);
        assert_eq!(*meta["title"], Value::from("Song"));
    }

    fn image(w: i32, data: Vec<u8>) -> Value<'static> {
        Value::Structure(
            StructureBuilder::new()
                .add_field(w)
                .add_field(1i32)
                .add_field(w * 4)
                .add_field(true)
                .add_field(8i32)
                .add_field(4i32)
                .add_field(data)
                .build()
                .unwrap(),
        )
    }

    #[test]
    fn pictures_and_icons_arrive_as_plain_bytes() {
        let gicon = |kind: &str, v: Value<'static>| {
            Value::Structure(
                StructureBuilder::new()
                    .add_field(kind.to_owned())
                    .append_field(Value::Value(Box::new(v)))
                    .build()
                    .unwrap(),
            )
        };
        let f = read(vec![
            ("img", image(2, vec![1, 2, 3, 4, 5, 6, 7, 8])),
            ("img-wrapped", Value::Value(Box::new(image(1, vec![9; 4])))),
            // Wider than any picture read: its bytes aren't even copied.
            ("img-wide", image(4096, vec![0; 4096 * 4])),
            ("img-wrong", Value::from("not a picture")),
            ("icon-bytes", gicon("bytes", Value::from(vec![1u8, 2]))),
            ("icon-file", gicon("file", Value::from("file:///a.png"))),
            ("icon-themed", gicon("themed", strings(&["mail-unread"]))),
            ("icon-wrong", Value::from(3u32)),
            ("title", Value::from("after")),
        ]);
        let img = &f.images["img"];
        assert_eq!(
            (
                img.width,
                img.height,
                img.stride,
                img.alpha,
                img.bits,
                img.channels
            ),
            (2, 1, 8, true, 8, 4)
        );
        assert_eq!(img.data, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(f.images["img-wrapped"].data, [9; 4]);
        assert_eq!(f.images.len(), 2);
        assert_eq!(f.icons["icon-bytes"], GIcon::Bytes(vec![1, 2]));
        assert_eq!(f.icons["icon-file"], GIcon::File("file:///a.png".into()));
        assert_eq!(f.icons.len(), 2);
        assert!(f.values.contains_key("title"));
    }

    #[test]
    fn one_variant_is_read_within_the_allowance() {
        let msg = message(&Value::from("Spotify"));
        let v = msg.body().deserialize::<SmallValue>().unwrap();
        assert_eq!(*v.0.unwrap(), Value::from("Spotify"));
        let msg = message(&Value::from(vec![0u8; VALUES_MOST + 1]));
        assert_eq!(
            msg.body().deserialize::<SmallValue>().unwrap(),
            SmallValue(None)
        );
        let msg = message(&(vec!["a", "b"], 3u32));
        let (SkippedStrings, n) = msg.body().deserialize::<(SkippedStrings, u32)>().unwrap();
        assert_eq!(n, 3);
    }

    #[test]
    fn empty_lists_of_a_wide_struct_use_up_the_allowance() {
        // Each empty list takes 4 bytes in the message, but its signature is
        // copied for every one kept.
        let wide = Signature::try_from(format!("({})", "i".repeat(200)).as_str()).unwrap();
        let lists = |n: usize| {
            let mut outer = Array::new(&Signature::array(wide.clone()));
            for _ in 0..n {
                outer.append(Value::Array(Array::new(&wide))).unwrap();
            }
            Value::Array(outer)
        };
        let f = read(vec![
            ("few", lists(3)),
            ("many", lists(VALUES_MOST / 2)),
            ("title", Value::from("still read")),
        ]);
        assert_eq!(*f.values["few"], lists(3));
        assert!(!f.values.contains_key("many"));
        assert_eq!(*f.values["title"], Value::from("still read"));
    }

    #[test]
    fn signatures_split_into_their_parts() {
        assert_eq!(first_len(b"a{sv}i"), Some(5));
        assert_eq!(first_len(b"(i(ay))s"), Some(7));
        assert_eq!(first_len(b"(i"), None);
        assert_eq!(
            struct_fields("(sa{sv}(ii)v)"),
            Some(vec!["s", "a{sv}", "(ii)", "v"])
        );
        assert_eq!(dict_parts("a{sa{sv}}"), Some(("s", "a{sv}")));
        assert_eq!(dict_parts("as"), None);
        assert_eq!(dict_parts("a{sii}"), None);
        // More than one type, or a broken one: not a variant's signature.
        for bad in [
            "a(i)i",
            "a(t){uo}x",
            "ii",
            "",
            "a",
            "()",
            "(i}",
            "{sv}",
            "a{(i)s}",
            "z",
        ] {
            assert!(!one_type(bad), "{bad}");
        }
        for good in ["v", "h", "a{sv}", "(iiibiiay)", "a(sa{sv})", "aay"] {
            assert!(one_type(good), "{good}");
        }
        assert_eq!(struct_fields("(i)i"), None);
        assert_eq!(struct_fields("(ii"), None);
    }

    /// The notifications' hints, read as the notification server reads them.
    struct Hints;

    impl Type for Hints {
        const SIGNATURE: &'static Signature = FIELDS;
    }

    impl<'de> serde::Deserialize<'de> for Hints {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            fields(d, by_name).map(|_| Self)
        }
    }

    /// Reads `bytes`, an `(a{sv}u)` body, every way an `a{sv}` is read
    /// here, on another thread: Err when it took longer than a few seconds
    /// or panicked.
    fn read_within(bytes: Vec<u8>) -> Result<[bool; 3], String> {
        use zbus::zvariant::{
            serialized::{Context, Data},
            LE,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let data = Data::new(bytes, Context::new_dbus(LE, 0));
            let read = [
                data.deserialize_for_signature::<_, (All, u32)>("(a{sv}u)")
                    .is_ok(),
                data.deserialize_for_signature::<_, (Hints, u32)>("(a{sv}u)")
                    .is_ok(),
                data.deserialize_for_signature::<_, (SmallValue,)>("(v)")
                    .is_ok(),
            ];
            let _ = tx.send(read);
        });
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|e| format!("still reading or panicked: {e}"))
    }

    /// An `(a{sv}u)` body by hand: one entry "k" whose variant says `sig`
    /// (which may be anything) and holds `payload` (padding first, to 8),
    /// then 77.
    fn one_entry(sig: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut b: Vec<u8> = Vec::new();
        b.extend([0; 8]); // the dictionary's length, then padding
        b.extend(1u32.to_le_bytes());
        b.extend(b"k\0");
        b.push(sig.len() as u8);
        b.extend(sig);
        b.push(0);
        b.resize(b.len().next_multiple_of(8), 0);
        b.extend(payload);
        let len = (b.len() - 8) as u32;
        b[..4].copy_from_slice(&len.to_le_bytes());
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(77u32.to_le_bytes());
        b
    }

    #[test]
    fn a_variant_signature_of_more_than_one_type_is_refused_at_once() {
        // The variant says "a(i)i" over a list of 8 bytes. Read as a list of
        // `(i)`, each struct used to take no bytes and the list never ended.
        let b = one_entry(b"a(i)i", &[8, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(b.len(), 44);
        let start = std::time::Instant::now();
        assert_eq!(read_within(b), Ok([false; 3]));
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    /// A small generator, so the bytes below are the same on every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// A value of some type, nested up to `depth`.
    fn any_value(r: &mut Rng, depth: u32) -> Value<'static> {
        match if depth == 0 { r.below(4) } else { r.below(8) } {
            0 => Value::U8(r.below(256) as u8),
            1 => Value::from(r.below(1 << 20) as i32),
            2 => Value::from(format!("s{}", r.below(100))),
            3 => Value::from(r.below(2) == 1),
            4 => Value::Value(Box::new(any_value(r, depth - 1))),
            5 => Value::from(vec![r.below(256) as u8; r.below(40)]),
            6 => {
                let mut b = StructureBuilder::new();
                for _ in 0..=r.below(3) {
                    b = b.append_field(any_value(r, depth - 1));
                }
                Value::Structure(b.build().unwrap())
            }
            _ => {
                let mut a = Array::new(&Signature::try_from("(is)").unwrap());
                for i in 0..r.below(4) {
                    let s = StructureBuilder::new()
                        .add_field(i as i32)
                        .add_field(format!("e{i}"))
                        .build()
                        .unwrap();
                    a.append(Value::Structure(s)).unwrap();
                }
                Value::Array(a)
            }
        }
    }

    /// A whole type's signature, nested up to `depth`.
    fn any_type(r: &mut Rng, depth: u32) -> String {
        match if depth == 0 { 0 } else { r.below(5) } {
            0 | 1 => (BASIC[r.below(BASIC.len())] as char).to_string(),
            2 => format!("a{}", any_type(r, depth - 1)),
            3 => format!("a{{s{}}}", any_type(r, depth - 1)),
            _ => {
                let fields: String = (0..=r.below(2)).map(|_| any_type(r, depth - 1)).collect();
                format!("({fields})")
            }
        }
    }

    #[test]
    fn mangled_messages_never_hang_or_panic_the_reader() {
        use zbus::zvariant::{serialized::Context, to_bytes, LE};
        // Signature characters too, so mangled signatures come up often.
        const SIG: &[u8] = b"ybnqiuxtdsogvah(){}";
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        let start = std::time::Instant::now();
        let mut rounds = 0;
        // Bounded both ways: a few thousand messages, at most a few seconds.
        while rounds < 3000 && start.elapsed() < std::time::Duration::from_secs(8) {
            rounds += 1;
            let map: HashMap<String, Value> = (0..=r.below(3))
                .map(|i| {
                    let key = ["k", "img", "icon", "skip"][r.below(4)];
                    (format!("{key}{i}"), any_value(&mut r, 3))
                })
                .collect();
            let mut bytes = to_bytes(Context::new_dbus(LE, 0), &(map, 77u32))
                .unwrap()
                .to_vec();
            // Whole, it reads (the checks refuse no real message).
            let whole = read_within(bytes.clone()).map(|[all, hints, _]| (all, hints));
            assert_eq!(whole, Ok((true, true)), "round {rounds}: {bytes:?}");
            for _ in 0..=r.below(3) {
                let at = r.below(bytes.len());
                bytes[at] = match r.below(2) {
                    0 => SIG[r.below(SIG.len())],
                    _ => r.below(256) as u8,
                };
            }
            if let Err(e) = read_within(bytes.clone()) {
                panic!("round {rounds}: {e}: {bytes:?}");
            }
            // A made-up variant signature, often of more than one type or
            // broken, over a few small numbers (lists short enough to end).
            let mut sig: Vec<u8> = (0..=r.below(2))
                .flat_map(|_| any_type(&mut r, 2).into_bytes())
                .collect();
            if r.below(4) == 0 {
                let at = r.below(sig.len());
                sig[at] = SIG[r.below(SIG.len())];
            }
            let payload: Vec<u8> = (0..r.below(10))
                .flat_map(|_| ([0, 1, 2, 4, 8, 16][r.below(6)] as u32).to_le_bytes())
                .collect();
            let bytes = one_entry(&sig, &payload);
            if let Err(e) = read_within(bytes.clone()) {
                panic!("round {rounds}: {e}: {bytes:?}");
            }
        }
    }
}
