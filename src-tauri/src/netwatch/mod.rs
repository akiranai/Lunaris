//! The Network page (version 4): what each of the owner's programs moved over TCP since the page opened,
//! and the week's totals from History. Remote addresses are shown live only: they are never logged,
//! stored on disk, exported or put in the health report.

pub mod parse;
mod watch;
pub mod week;

pub use parse::{parse_ss, Conn};
pub use watch::{ProgramRow, View, Watch};
pub use week::{week_days, NetDay};
