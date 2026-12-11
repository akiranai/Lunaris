//! Home-folder scanner (spec 7.4): a parallel walk into an in-memory tree.

mod bigfiles;
mod findstream;
mod mounts;
mod protect;
mod state;
mod tree;
mod walk;

pub use bigfiles::{view as big_view, BigCollector, BigFile, BigFiles, BigRow, BigView};
pub use findstream::{parse_find_stream, parse_find_stream_into, FindStats};
pub use mounts::{known_mounts, parse_mounts, prune_list, Mount};
pub use protect::{builtin_protected, contains_protected, is_protected};
pub use tree::{Entry, Listing, Node, NodeKind, TreeStore};
pub use walk::{scan, scan_streaming, Progress, ScanOptions};
pub use state::{ScanState, ScanStatus};
