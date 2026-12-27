//! Page labels (§12.4.2): the labels a source gives its pages, and the
//! labels of the pages copied, written as ranges of their own.
//!
//! A label is a prefix and a number in a style (decimal, roman, letters, or
//! none). The source's ranges are read from its `/PageLabels` number tree;
//! a page before the first range, or in a file without labels, is labelled
//! with its own page number, as a viewer shows it.

use crate::crypt::Crypt;
use hayro_syntax::object::{
    Dict, MaybeRef, Name as SrcName, Object, ObjectIdentifier, String as SrcString,
};
use hayro_syntax::Pdf as Source;
use pdf_writer::{Name, Obj, Str};
use std::collections::HashSet;

const MAX_DEPTH: usize = 32;

/// A page's label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Label {
    /// `D`, `R`, `r`, `A` or `a`; `None` for the prefix alone.
    style: Option<u8>,
    prefix: Vec<u8>,
    number: i32,
}

impl Label {
    /// Page `index` (0-based) numbered as a viewer does without labels.
    pub(super) fn plain(index: usize) -> Label {
        Label {
            style: Some(b'D'),
            prefix: Vec::new(),
            number: i32::try_from(index).map_or(i32::MAX, |i| i.saturating_add(1)),
        }
    }

    /// Whether `self` carries on the range `before` is in.
    fn follows(&self, before: &Label) -> bool {
        self.style == before.style
            && self.prefix == before.prefix
            && (self.style.is_none() || Some(self.number) == before.number.checked_add(1))
    }
}

/// A source's page labels: the first page index of each range, and its
/// label. Read once per source, as a split reads it for every part.
pub struct PageLabels(Option<Vec<(usize, Label)>>);

impl PageLabels {
    /// The source's ranges, if it has a `/PageLabels` tree.
    pub fn new(src: &Source) -> PageLabels {
        let tree = src
            .xref()
            .get::<Dict<'_>>(src.xref().root_id())
            .and_then(|c| c.get::<Dict<'_>>(b"PageLabels"));
        PageLabels(tree.map(|tree| {
            let mut ranges = Vec::new();
            number_tree(src, &tree, &mut ranges, &mut HashSet::new(), 0);
            ranges
        }))
    }

    /// Whether the source has page labels.
    pub(super) fn any(&self) -> bool {
        self.0.is_some()
    }

    /// The label of page `index`: its own number without labels.
    pub(super) fn label(&self, index: usize) -> Label {
        let ranges = self.0.as_deref().unwrap_or_default();
        let at = ranges.partition_point(|r| r.0 <= index);
        match at.checked_sub(1).and_then(|i| ranges.get(i)) {
            Some((start, label)) => {
                let offset = i32::try_from(index - start).unwrap_or(i32::MAX);
                Label {
                    number: label.number.saturating_add(offset),
                    ..label.clone()
                }
            }
            None => Label::plain(index),
        }
    }
}

fn number_tree(
    src: &Source,
    node: &Dict<'_>,
    out: &mut Vec<(usize, Label)>,
    seen: &mut HashSet<ObjectIdentifier>,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        return;
    }
    if let Some(nums) = node.get::<hayro_syntax::object::Array<'_>>(b"Nums") {
        // Pair by pair: a value that doesn't resolve loses its pair only.
        let mut pairs = nums.raw_iter();
        while let (Some(key), Some(value)) = (pairs.next(), pairs.next()) {
            let value = match value {
                MaybeRef::Ref(r) => src.xref().get::<Dict<'_>>(r.into()),
                MaybeRef::NotRef(Object::Dict(dict)) => Some(dict),
                MaybeRef::NotRef(_) => None,
            };
            let key = match key {
                MaybeRef::NotRef(Object::Number(n)) if n.as_f64() >= 0.0 => n.as_f64() as usize,
                _ => continue,
            };
            // Keys rise through a well-formed tree: one that doesn't, in a
            // damaged file, is left out, so the ranges stay sorted.
            if let Some(dict) = value.filter(|_| out.last().is_none_or(|l| l.0 < key)) {
                out.push((key, range(&dict)));
            }
        }
    }
    if let Some(kids) = node.get::<hayro_syntax::object::Array<'_>>(b"Kids") {
        // Each node once: a node listed twice would be read exponentially often.
        for kid in kids.raw_iter() {
            if let MaybeRef::Ref(kid) = kid {
                if seen.insert(kid.into()) {
                    if let Some(kid) = src.xref().get::<Dict<'_>>(kid.into()) {
                        number_tree(src, &kid, out, seen, depth + 1);
                    }
                }
            }
        }
    }
}

/// A page label dictionary: the label of its range's first page.
fn range(dict: &Dict<'_>) -> Label {
    let style = dict.get::<SrcName>(b"S").and_then(|s| match s.as_ref() {
        [b @ (b'D' | b'R' | b'r' | b'A' | b'a')] => Some(*b),
        _ => None,
    });
    Label {
        style,
        prefix: dict
            .get::<SrcString>(b"P")
            .map(|p| p.as_bytes().to_vec())
            .unwrap_or_default(),
        // At least 1 (§12.4.2).
        number: dict.get::<i32>(b"St").filter(|&n| n >= 1).unwrap_or(1),
    }
}

/// Write `labels`, one per output page in order, as a `/PageLabels`
/// dictionary: a range where the labels stop following on.
pub(super) fn write(obj: Obj<'_>, labels: &[Label], mut crypt: Option<&mut Crypt>) {
    let mut starts: Vec<(i32, &Label, Vec<u8>)> = Vec::new();
    let mut before: Option<&Label> = None;
    for (index, label) in labels.iter().enumerate() {
        if !before.is_some_and(|b| label.follows(b)) {
            let prefix = super::seal(crypt.as_deref_mut(), &label.prefix).into_owned();
            starts.push((i32::try_from(index).unwrap_or(i32::MAX), label, prefix));
        }
        before = Some(label);
    }
    let mut dict = obj.dict();
    let mut nums = dict.insert(Name(b"Nums")).array();
    for (index, label, prefix) in &starts {
        nums.item(*index);
        let mut range = nums.push().dict();
        if let Some(style) = label.style {
            range.pair(Name(b"S"), Name(&[style]));
        }
        if !label.prefix.is_empty() {
            range.pair(Name(b"P"), Str(prefix));
        }
        if label.number != 1 && label.style.is_some() {
            range.pair(Name(b"St"), label.number);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{build, qpdf_check};
    use crate::{merge, organize, split, Files};

    /// A document of `pages` pages, with `extra` in its catalog.
    fn doc(pages: usize, extra: &str, more: &[&str]) -> Vec<u8> {
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", i + 3)).collect();
        let catalog = format!("<< /Type /Catalog /Pages 2 0 R {extra} >>");
        let tree = format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} /MediaBox [0 0 10 10] >>",
            kids.join(" ")
        );
        let mut objects = vec![catalog, tree];
        objects.extend((0..pages).map(|_| "<< /Type /Page /Parent 2 0 R >>".to_string()));
        objects.extend(more.iter().map(|m| m.to_string()));
        let refs: Vec<&str> = objects.iter().map(String::as_str).collect();
        build(&refs)
    }

    /// Front matter in roman numerals, then the body from 1: i ii 1 2.
    const BOOK: &str = "/PageLabels << /Nums [0 << /S /r >> 2 << /S /D >>] >>";

    /// A label as style, prefix and number.
    type Shown = (Option<u8>, Vec<u8>, i32);

    /// Each page's label; `None` without labels.
    fn labels(pdf: &[u8]) -> Option<Vec<Shown>> {
        let src = hayro_syntax::Pdf::new(pdf.to_vec()).unwrap();
        let labels = PageLabels::new(&src);
        labels.any().then_some(())?;
        Some(
            (0..src.pages().len())
                .map(|i| labels.label(i))
                .map(|l| (l.style, l.prefix, l.number))
                .collect(),
        )
    }

    fn roman(n: i32) -> Shown {
        (Some(b'r'), Vec::new(), n)
    }

    fn decimal(n: i32) -> Shown {
        (Some(b'D'), Vec::new(), n)
    }

    /// The output's `/Nums` array as written.
    fn nums(pdf: &[u8]) -> String {
        let text = String::from_utf8_lossy(pdf);
        let at = text.find("/Nums").expect("page labels");
        text[at..].split("]").next().unwrap().to_string()
    }

    #[test]
    fn merge_keeps_each_files_labels() {
        let files = Files::from_vecs(vec![doc(4, BOOK, &[]), doc(2, "", &[])]);
        let out = merge(&files).unwrap();
        qpdf_check(&out);
        // The second file has none: its pages count from 1, as on their own.
        assert_eq!(
            labels(&out).unwrap(),
            [
                roman(1),
                roman(2),
                decimal(1),
                decimal(2),
                decimal(1),
                decimal(2)
            ]
        );
        assert_eq!(nums(&out), "/Nums[0<</S/r>>2<</S/D>>4<</S/D>>");
    }

    #[test]
    fn merge_writes_none_when_no_file_has_labels() {
        let files = Files::from_vecs(vec![doc(2, "", &[]), doc(1, "", &[])]);
        assert_eq!(labels(&merge(&files).unwrap()), None);
    }

    #[test]
    fn split_parts_keep_their_pages_labels() {
        let parts = split(
            &Files::from_vecs(vec![doc(4, BOOK, &[])]),
            &[vec![1, 2, 3], vec![3]],
        )
        .unwrap();
        assert_eq!(
            labels(&parts[0]).unwrap(),
            [roman(2), decimal(1), decimal(2)]
        );
        assert_eq!(labels(&parts[1]).unwrap(), [decimal(2)]);
        qpdf_check(&parts[0]);
    }

    #[test]
    fn organize_moves_labels_with_their_pages() {
        let out = organize(
            &Files::from_vecs(vec![doc(4, BOOK, &[])]),
            &[(3, 0), (0, 0), (1, 0)],
        )
        .unwrap();
        qpdf_check(&out);
        assert_eq!(labels(&out).unwrap(), [decimal(2), roman(1), roman(2)]);
    }

    #[test]
    fn reads_trees_prefixes_and_starts() {
        // A tree of two leaves, one value an object of its own; prefixes;
        // a range without a style shows its prefix alone.
        let pdf = doc(
            4,
            "/PageLabels << /Kids [7 0 R 8 0 R] >>",
            &[
                "<< /Limits [0 1] /Nums [0 << /P (Cover) >> 1 9 0 R] >>",
                "<< /Limits [3 3] /Nums [3 << /S /A /P (App-) /St 3 >>] >>",
                "<< /S /D /St 5 >>",
            ],
        );
        let parts = split(&Files::from_vecs(vec![pdf]), &[vec![0, 1, 2, 3]]).unwrap();
        assert_eq!(
            labels(&parts[0]).unwrap(),
            [
                (None, b"Cover".to_vec(), 1),
                decimal(5),
                decimal(6),
                (Some(b'A'), b"App-".to_vec(), 3),
            ]
        );
    }
}
