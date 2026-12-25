//! Where a match of a filter is in its source, so that the main tile can show it there.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Link {
    /// In a file: the byte offset it starts at.
    Offset(u64),
    /// In a file that is no longer at the path (it was rotated or emptied): the byte offset it
    /// started at. The source may still hold the lines.
    Earlier(u64),
    /// Among the lines of a command or a timeline: the sequence number of its first line.
    Seq(u64),
}

impl Link {
    /// The byte offset, for a match in a file.
    pub fn offset(self) -> Option<u64> {
        match self {
            Self::Offset(offset) | Self::Earlier(offset) => Some(offset),
            Self::Seq(_) => None,
        }
    }
}
