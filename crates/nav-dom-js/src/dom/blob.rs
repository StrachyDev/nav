// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `Blob` of strings and of other blobs: its constructor and options,
//! `size`, `type`, `slice` and `text()`. Parts that are buffers or typed
//! arrays would need them in nav-js, which has none yet; `arrayBuffer`,
//! `bytes`, `stream` and `textStream` are refused (docs/compilation.md,
//! M6an).

use std::rc::Rc;
use std::sync::Arc;

use nav_js::{
    Error, HostClass, HostContext, HostObject, HostValue, Member, script_error, unsupported,
};

use super::{BLOB, Dom, class};

/// What a blob holds: its bytes, shared with the blobs sliced from it or
/// made of it, and its type.
#[derive(Clone)]
pub(super) struct BlobData {
    bytes: Rc<[u8]>,
    start: usize,
    end: usize,
    kind: Arc<str>,
}

impl BlobData {
    fn bytes(&self) -> &[u8] {
        &self.bytes[self.start..self.end]
    }
}

/// The class of `Blob`, whose objects are transient: the scripts' letting
/// go of one forgets its bytes.
pub(super) fn blob_class() -> HostClass {
    HostClass {
        transient: true,
        promising: vec!["text"],
        ..class(
            "Blob",
            None,
            vec![
                ("slice", 0),
                ("text", 0),
                // Methods, as in Chromium, that refuse.
                ("arrayBuffer", 0),
                ("bytes", 0),
                ("stream", 0),
                ("textStream", 0),
            ],
            vec![("size", false), ("type", false)],
        )
    }
}

/// A `TypeError` of the constructor.
fn construct_error(message: &str) -> Error {
    script_error(
        "TypeError",
        &format!("Failed to construct 'Blob': {message}"),
    )
}

/// A type as a blob keeps it: in ASCII lowercase, or empty when a
/// character is outside U+0020 to U+007E.
fn blob_type(text: &str) -> Arc<str> {
    if text.chars().all(|ch| matches!(ch, '\u{20}'..='\u{7e}')) {
        Arc::from(text.to_ascii_lowercase())
    } else {
        Arc::from("")
    }
}

/// The lines of a string part ended as the system ends them, for
/// `endings: 'native'`: on Windows, `\r\n`, `\r` and `\n` all become
/// `\r\n`.
fn native_endings(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\r\n");
            }
            '\n' => out.push_str("\r\n"),
            other => out.push(other),
        }
    }
    out
}

/// A `[Clamp] long long`: `NaN` is 0, the rest clamped to the range and
/// rounded to the nearest integer, halves to the even one.
fn clamp_long_long(number: f64) -> f64 {
    if number.is_nan() {
        return 0.0;
    }
    let clamped = number.clamp(-9_223_372_036_854_775_808.0, 9_223_372_036_854_775_807.0);
    clamped.round_ties_even() + 0.0
}

/// The text of bytes, as `text()` decodes them: UTF-8, a byte order mark
/// first dropped, and each maximal invalid sequence one U+FFFD, as the
/// Encoding standard decodes.
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// A part of a new blob.
enum Part {
    Text(Arc<str>),
    Blob(BlobData),
}

impl Dom {
    /// The blob `value` is, if it is one.
    fn blob_of(&self, cx: &HostContext<'_>, value: &HostValue) -> Option<BlobData> {
        let object = cx.host_object(value)?;
        if object.class != BLOB {
            return None;
        }
        self.blobs.borrow().get(&object.id).cloned()
    }

    /// A new blob of `data`.
    fn new_blob(&self, cx: &mut HostContext<'_>, data: BlobData) -> Result<HostValue, Error> {
        let id = self.next_blob.get();
        self.next_blob.set(id + 1);
        self.blobs.borrow_mut().insert(id, data);
        Ok(HostValue::Script(cx.wrap(HostObject { class: BLOB, id })?))
    }

    /// `new Blob(blobParts, options)`: the parts, each a blob or a string,
    /// then the options in their order (`endings`, `type`).
    pub(super) fn construct_blob(
        &self,
        cx: &mut HostContext<'_>,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let parts = args.first().cloned().unwrap_or(HostValue::Undefined);
        let mut pieces = Vec::new();
        match &parts {
            HostValue::Undefined => {}
            HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&parts) => {
                let Some(values) = cx.iterate(&parts)? else {
                    return Err(construct_error(
                        "The object must have a callable @@iterator property.",
                    ));
                };
                for value in &values {
                    if let Some(blob) = self.blob_of(cx, value) {
                        pieces.push(Part::Blob(blob));
                    } else if cx.is_symbol(value) {
                        return Err(construct_error("Cannot convert a Symbol value to a string"));
                    } else {
                        pieces.push(Part::Text(cx.to_string(value)?));
                    }
                }
            }
            _ => {
                return Err(construct_error(
                    "The provided value cannot be converted to a sequence.",
                ));
            }
        }
        let options = args.get(1).cloned().unwrap_or(HostValue::Undefined);
        let mut native = false;
        let mut kind = Arc::from("");
        match &options {
            HostValue::Undefined | HostValue::Null => {}
            HostValue::Object(_) | HostValue::Script(_) if !cx.is_symbol(&options) => {
                let endings = cx.get(&options, "endings")?;
                if !matches!(endings, HostValue::Undefined) {
                    if cx.is_symbol(&endings) {
                        return Err(unsupported(
                            "a symbol as the `endings` of `Blob` is not supported yet",
                        ));
                    }
                    let text = cx.to_string(&endings)?;
                    match &*text {
                        "transparent" => {}
                        "native" => native = true,
                        _ => {
                            return Err(construct_error(&format!(
                                "Failed to read the 'endings' property from 'BlobPropertyBag': The provided value '{text}' is not a valid enum value of type EndingType."
                            )));
                        }
                    }
                }
                let value = cx.get(&options, "type")?;
                if !matches!(value, HostValue::Undefined) {
                    if cx.is_symbol(&value) {
                        return Err(construct_error(
                            "Failed to read the 'type' property from 'BlobPropertyBag': Cannot convert a Symbol value to a string",
                        ));
                    }
                    kind = blob_type(&cx.to_string(&value)?);
                }
            }
            _ => {
                return Err(construct_error(
                    "The provided value is not of type 'BlobPropertyBag'.",
                ));
            }
        }
        if native && !cfg!(windows) {
            return Err(unsupported(
                "`endings: 'native'` of `Blob` is not supported yet off Windows: Chromium's line ending there is not checked",
            ));
        }
        let mut bytes = Vec::new();
        for piece in pieces {
            match piece {
                Part::Text(text) if native => {
                    bytes.extend_from_slice(native_endings(&text).as_bytes())
                }
                Part::Text(text) => bytes.extend_from_slice(text.as_bytes()),
                Part::Blob(blob) => bytes.extend_from_slice(blob.bytes()),
            }
        }
        let end = bytes.len();
        self.new_blob(
            cx,
            BlobData {
                bytes: Rc::from(bytes),
                start: 0,
                end,
                kind,
            },
        )
    }

    /// A member of `Blob`, on blob `id`.
    pub(super) fn blob_member(
        &self,
        cx: &mut HostContext<'_>,
        member: Member,
        id: u64,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let data = self
            .blobs
            .borrow()
            .get(&id)
            .cloned()
            .ok_or_else(|| unsupported("a blob the page forgot"))?;
        match member.name {
            "size" => Ok(HostValue::Number(data.bytes().len() as f64)),
            "type" => Ok(HostValue::String(Arc::clone(&data.kind))),
            "slice" => self.slice(cx, &data, args),
            "arrayBuffer" | "bytes" => Err(unsupported(format!(
                "`{}` of `Blob` is not supported yet: nav-js has no buffers or typed arrays",
                member.name
            ))),
            "stream" | "textStream" => Err(unsupported(format!(
                "`{}` of `Blob` is not supported yet: nav-js has no streams",
                member.name
            ))),
            // A promise, settled once the current task ends, as Chromium
            // reads a blob in another process: after the tasks it queues.
            _ => {
                let text = decode(data.bytes());
                let promise = cx.new_promise()?;
                cx.keep(promise);
                cx.queue_task_later(move |cx| {
                    let result = cx.resolve(promise, HostValue::String(Arc::from(text)));
                    cx.release(promise);
                    result
                });
                Ok(HostValue::Script(promise))
            }
        }
    }

    /// `slice(start, end, contentType)`: the bytes from `start` to `end`,
    /// both relative to the end when negative, in a blob of `contentType`,
    /// empty when not given.
    fn slice(
        &self,
        cx: &mut HostContext<'_>,
        data: &BlobData,
        args: &[HostValue],
    ) -> Result<HostValue, Error> {
        let size = data.bytes().len() as f64;
        let mut position = |index: usize, default: f64| -> Result<f64, Error> {
            match args.get(index) {
                None | Some(HostValue::Undefined) => Ok(default),
                Some(value) if cx.is_symbol(value) => Err(unsupported(
                    "a symbol as a position of `slice` of `Blob` is not supported yet",
                )),
                Some(value) => {
                    let number = clamp_long_long(cx.to_number(value)?);
                    Ok(if number < 0.0 {
                        (size + number).max(0.0)
                    } else {
                        number.min(size)
                    })
                }
            }
        };
        let start = position(0, 0.0)?;
        let end = position(1, size)?;
        let kind = match args.get(2) {
            None | Some(HostValue::Undefined) => Arc::from(""),
            Some(value) if cx.is_symbol(value) => {
                return Err(unsupported(
                    "a symbol as the type of `slice` of `Blob` is not supported yet",
                ));
            }
            Some(value) => blob_type(&cx.to_string(value)?),
        };
        let span = (end - start).max(0.0);
        // Whole numbers within the blob's size.
        let start = data.start + start as usize;
        let end = start + span as usize;
        self.new_blob(
            cx,
            BlobData {
                bytes: Rc::clone(&data.bytes),
                start,
                end,
                kind,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{blob_type, clamp_long_long, decode, native_endings};

    #[test]
    fn blobs_convert_as_chromium() {
        assert_eq!(
            &*blob_type("Text/HTML; Charset=UTF-8"),
            "text/html; charset=utf-8"
        );
        assert_eq!(&*blob_type("a\u{e9}"), "");
        assert_eq!(&*blob_type("a\tb"), "");
        assert_eq!(native_endings("a\r\nb\rc\n\r"), "a\r\nb\r\nc\r\n\r\n");
        for (number, clamped) in [
            (1.5, 2.0),
            (2.5, 2.0),
            (-1.5, -2.0),
            (f64::NAN, 0.0),
            (-0.4, 0.0),
        ] {
            assert_eq!(
                clamp_long_long(number).to_bits(),
                f64::to_bits(clamped),
                "{number}"
            );
        }
        assert_eq!(decode(b"\xEF\xBB\xBF\xEF\xBB\xBFx"), "\u{feff}x");
        assert_eq!(decode(b"\x82\xAC\xF0"), "\u{fffd}\u{fffd}\u{fffd}");
        assert_eq!(decode(b"\xC3\xA9\xE2\x82"), "\u{e9}\u{fffd}");
    }
}
