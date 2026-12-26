//! The directory of extra images that XMP holds (Ultra HDR's `GContainer`): what it describes, the
//! videos it declares, and the decimal lengths in it that follow the main image's new length.

use super::MAX_IMAGES;
use crate::StegoError;
use crate::jpeg::edit::Patch;
use std::ops::Range;

const CONTAINER_NS: &str = "http://ns.google.com/photos/1.0/container/item/";
const CAMERA_NS: &str = "http://ns.google.com/photos/1.0/camera/";

/// The decimal `Item:Length` of the primary image in an XMP container, and its segment.
pub(super) struct PrimaryLength {
    text: Range<usize>,
    /// Whether the number is written with zeros before it, to a width of its own.
    padded: bool,
    segment_length_at: usize,
    segment_length: usize,
}

/// An Ultra HDR (`GContainer`) directory as read from XMP.
#[derive(Default)]
pub(super) struct Items {
    /// The lengths of the main image that are true, which follow a new one.
    pub(super) primary_length: Vec<PrimaryLength>,
    pub(super) primary_seen: bool,
    pub(super) primary_padding: usize,
    /// Each gain map's length and padding, in file order.
    pub(super) auxiliary: Vec<(usize, usize)>,
    /// Whether there is any container item.
    pub(super) any: bool,
    /// Whether an item names what a file that ends with its main image cannot have: a gain map,
    /// other data with a length, padding, or a length of the main image that is not its own.
    pub(super) absent: bool,
    pub(super) motion_video: bool,
    /// A video declared after a fault ([`Container::late_video`]).
    pub(super) late_video: bool,
    /// Whether an item was faulty. Earlier versions stopped at a packet's first fault and passed
    /// over what later ones say of the images it left out: a video declared after it, in this
    /// packet or a later one, did not refuse the photo, which may hold a record and must still
    /// open.
    faulty: bool,
}

/// An XMP packet: its bytes in the file, and its segment's length field and length.
pub(super) struct Packet {
    pub(super) range: Range<usize>,
    pub(super) segment_length_at: usize,
    pub(super) segment_length: usize,
}

/// The patches that write `value` in place of every one of `lengths`, which stand in file order,
/// and the length of each segment whose numbers change their width. A number padded with zeros
/// keeps its width, unless the new one is wider.
pub(super) fn follow(lengths: &[PrimaryLength], value: usize) -> Result<Vec<Patch>, StegoError> {
    let mut patches = Vec::new();
    for packet in lengths.chunk_by(|a, b| a.segment_length_at == b.segment_length_at) {
        let old = packet[0].segment_length;
        let mut new = old;
        for number in packet {
            let width = if number.padded { number.text.len() } else { 0 };
            let text = format!("{value:0width$}").into_bytes();
            // The segment holds the number it counts.
            new = new - number.text.len() + text.len();
            patches.push(Patch {
                range: number.text.clone(),
                bytes: text,
            });
        }
        if new != old {
            let at = packet[0].segment_length_at;
            let new = u16::try_from(new).map_err(|_| StegoError::Metadata)?;
            patches.push(Patch {
                range: at..at + 2,
                bytes: new.to_be_bytes().to_vec(),
            });
        }
    }
    Ok(patches)
}

impl Items {
    /// Forgets what XMP describes and a file that ends with its main image does not have, and says
    /// whether there was any. An editor that drops a gain map can leave its entry there, or the
    /// length of the image it had; with nothing after the image such numbers point at nothing, and
    /// no new length of the image makes them any falser (DEVIATIONS.md H20).
    pub(super) fn forget_absent(&mut self) -> bool {
        self.auxiliary.clear();
        self.primary_padding = 0;
        self.absent
    }

    /// Reads the directory of one XMP packet: the primary image, gain maps and motion videos. Any
    /// other item with a length is a fault, as is an item whose fields are not of their form. A
    /// fault ends the reading of a file with data after its image. In a file without any, the
    /// faulty item is passed over and kept as it is, and the rest of the packet is still read; an
    /// unreadable packet says nothing (DEVIATIONS.md H2).
    pub(super) fn read(
        &mut self,
        bytes: &[u8],
        packet: &Packet,
        primary_end: usize,
        tail_free: bool,
    ) -> Result<(), StegoError> {
        let read = std::str::from_utf8(&bytes[packet.range.clone()])
            .map_err(|_| StegoError::Metadata)
            .and_then(|text| self.read_text(text, packet, primary_end, tail_free));
        if tail_free { Ok(()) } else { read }
    }

    fn read_text(
        &mut self,
        text: &str,
        packet: &Packet,
        primary_end: usize,
        tail_free: bool,
    ) -> Result<(), StegoError> {
        // OM System packets end with one NUL outside the XML.
        let text = text.strip_suffix('\0').unwrap_or(text);
        // Every node takes source bytes, so the packet's length bounds the tree; no DTD expands it.
        let nodes_limit = u32::try_from(text.len() + 1).map_err(|_| StegoError::Metadata)?;
        let document = roxmltree::Document::parse_with_options(
            text,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit,
                ..Default::default()
            },
        )
        .map_err(|_| StegoError::Metadata)?;
        for node in document.descendants().filter(roxmltree::Node::is_element) {
            // Older Pixel files declare their video outside the container, as an attribute or an
            // element of the camera namespace.
            let video = |name| {
                node.attribute((CAMERA_NS, name)) == Some("1")
                    || (node.tag_name().namespace() == Some(CAMERA_NS)
                        && node.tag_name().name() == name
                        && node.text().map(str::trim) == Some("1"))
            };
            if video("MicroVideo") || video("MotionPhoto") {
                self.declare_video();
            }
            let item = self.item(node, text, packet, primary_end);
            self.faulty |= item.is_err();
            if !tail_free {
                item?;
            }
            if node.attribute((CONTAINER_NS, "Semantic")) == Some("MotionPhoto") {
                self.declare_video();
            }
        }
        Ok(())
    }

    /// Takes note of a declared video, behind a fault or not.
    const fn declare_video(&mut self) {
        self.late_video |= self.faulty;
        self.motion_video |= !self.faulty;
    }

    /// Reads the container item that `node` is, if it is one.
    fn item(
        &mut self,
        node: roxmltree::Node<'_, '_>,
        text: &str,
        packet: &Packet,
        primary_end: usize,
    ) -> Result<(), StegoError> {
        self.any |= node.tag_name().namespace() == Some(CONTAINER_NS)
            || node
                .attributes()
                .any(|a| a.namespace() == Some(CONTAINER_NS));
        let semantic = node.attribute((CONTAINER_NS, "Semantic"));
        let length = item_field(node, "Length");
        let own = match semantic {
            Some("Primary") => self.own_length(length, text, packet, primary_end),
            _ => Ok(true),
        };
        // A gain map, or other data with a length, is described whatever the form of its fields,
        // and so is another length of the main image.
        self.absent |= match semantic {
            Some("Primary") => own == Ok(false),
            Some("MotionPhoto") => false,
            Some("GainMap") => true,
            _ => length.is_some(),
        };
        let padding = node
            .attribute((CONTAINER_NS, "Padding"))
            .map(decimal)
            .transpose()?
            .unwrap_or(0);
        self.absent |= padding != 0;
        let jpeg = node.attribute((CONTAINER_NS, "Mime")) == Some("image/jpeg");
        match semantic {
            Some("Primary") => {
                if std::mem::replace(&mut self.primary_seen, true) || !jpeg || own != Ok(true) {
                    return Err(StegoError::Metadata);
                }
                self.primary_padding = padding;
            }
            Some("MotionPhoto") => {}
            Some("GainMap") => {
                let value = decimal(length.ok_or(StegoError::Metadata)?.value())?;
                if !self.primary_seen
                    || value == 0
                    || self.auxiliary.len() >= MAX_IMAGES - 1
                    || !jpeg
                {
                    return Err(StegoError::Metadata);
                }
                self.auxiliary.push((value, padding));
            }
            _ if length.is_some() || padding != 0 => return Err(StegoError::TrailingData),
            _ => {}
        }
        Ok(())
    }

    /// Whether what a main image's item says of its length is no other image's: none, a 0, which
    /// is a placeholder, or the true one, which is noted to follow a new one, whatever is wrong
    /// with the item besides. Fails for a length that is no plain decimal.
    fn own_length(
        &mut self,
        length: Option<roxmltree::Attribute<'_, '_>>,
        text: &str,
        packet: &Packet,
        primary_end: usize,
    ) -> Result<bool, StegoError> {
        let Some(length) = length else {
            return Ok(true);
        };
        let value = decimal(length.value())?;
        let span = length.range_value();
        if &text[span.clone()] != length.value() {
            return Err(StegoError::Metadata);
        }
        if value == primary_end {
            self.primary_length.push(PrimaryLength {
                text: packet.range.start + span.start..packet.range.start + span.end,
                padded: length.value().starts_with('0'),
                segment_length_at: packet.segment_length_at,
                segment_length: packet.segment_length,
            });
        }
        Ok(value == 0 || value == primary_end)
    }

    /// One past the last image and its padding, checking each declared gain map against the
    /// images found.
    pub(super) fn end(
        &self,
        ranges: &[Range<usize>],
        file_length: usize,
    ) -> Result<usize, StegoError> {
        if self.auxiliary.is_empty() {
            if self.primary_padding != 0 && ranges.len() != 1 {
                return Err(StegoError::Metadata);
            }
            return ranges
                .last()
                .ok_or(StegoError::Metadata)?
                .end
                .checked_add(self.primary_padding)
                .filter(|n| *n <= file_length)
                .ok_or(StegoError::Metadata);
        }
        if self.auxiliary.len() != ranges.len() - 1 {
            return Err(StegoError::Metadata);
        }
        let mut end = ranges[0]
            .end
            .checked_add(self.primary_padding)
            .ok_or(StegoError::Metadata)?;
        for ((length, padding), range) in self.auxiliary.iter().zip(&ranges[1..]) {
            if range.start != end || range.len() != *length {
                return Err(StegoError::Metadata);
            }
            end = range
                .end
                .checked_add(*padding)
                .ok_or(StegoError::Metadata)?;
        }
        if end > file_length {
            return Err(StegoError::Metadata);
        }
        Ok(end)
    }
}

/// The attribute `name` of a container item, with its place in the packet.
fn item_field<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Attribute<'a, 'input>> {
    node.attributes()
        .find(|a| a.namespace() == Some(CONTAINER_NS) && a.name() == name)
}

/// A decimal of at most ten digits.
fn decimal(text: &str) -> Result<usize, StegoError> {
    if text.is_empty() || text.len() > 10 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(StegoError::Metadata);
    }
    text.parse().map_err(|_| StegoError::Metadata)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::jpeg::edit::apply;

    /// `body` as a segment's length and body, the length counting itself, and each number in it as
    /// a true length of the main image.
    fn numbers(body: &str) -> (Vec<u8>, Vec<PrimaryLength>) {
        let length = body.len() + 2;
        let bytes = [&(length as u16).to_be_bytes(), body.as_bytes()].concat();
        let mut found = Vec::new();
        let mut at = 2;
        for word in body.split(' ') {
            if word.bytes().all(|b| b.is_ascii_digit()) {
                found.push(PrimaryLength {
                    text: at..at + word.len(),
                    padded: word.starts_with('0'),
                    segment_length_at: 0,
                    segment_length: length,
                });
            }
            at += word.len() + 1;
        }
        (bytes, found)
    }

    #[test]
    fn a_new_length_widens_or_narrows_its_number_and_the_segment_with_it() {
        for (old, value, new) in [
            ("a 9999 b", 10_000, "a 10000 b"),
            ("a 10000 b", 9_999, "a 9999 b"),
            ("a 09999 b", 10_000, "a 10000 b"),
            ("a 00999 b", 7, "a 00007 b"),
            // Wider than the zeros left room for.
            ("a 09999 b", 100_000, "a 100000 b"),
            // Two true numbers in one packet change its length together.
            ("a 9999 9999 b", 10_000, "a 10000 10000 b"),
            ("a 9999 009999 b", 10_000, "a 10000 010000 b"),
        ] {
            let (bytes, found) = numbers(old);
            let made = apply(&bytes, follow(&found, value).unwrap()).unwrap();
            assert_eq!(made, numbers(new).0, "{old} to {value}");
        }
    }

    #[test]
    fn a_segment_with_no_room_for_a_wider_number_refuses_the_new_length() {
        // 65,535 is the largest length a segment holds, its own two bytes counted.
        let body = |fill: usize| format!("{} 9999", "a".repeat(fill));
        let (bytes, found) = numbers(&body(65_535 - 2 - 5));
        assert_eq!(bytes[..2], [0xFF, 0xFF]);
        assert!(follow(&found, 9_998).is_ok());
        assert_eq!(follow(&found, 10_000).err(), Some(StegoError::Metadata));
        let (_, found) = numbers(&body(65_535 - 2 - 6));
        assert!(follow(&found, 10_000).is_ok());
    }
}
