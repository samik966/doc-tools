//! Native CLI for manual checks: `cargo run --example merge_cli -- out.pdf in1.pdf in2.pdf`
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files = args[1..]
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    let out = pdf_ops::merge(&pdf_ops::Files::from_vecs(files)).unwrap();
    std::fs::write(&args[0], out).unwrap();
}
