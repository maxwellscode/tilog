//! A source's filter tiles: opening one, changing its condition, closing it and moving it,
//! as `&`, `:close` and the filters box (`:filters`) do.

use anyhow::{Result, bail};

use super::{MAX_FILTER_TILES, Source};
use crate::filter::{Filter, FilterSpec};
use crate::spec::SourceSpec;
use crate::tile::Tile;

impl Source {
    /// Forks the focused tile: the new tile shows what the focused tile's filter matches
    /// (nothing to inherit when forking the main tile) *and* the new pattern.
    pub fn open_filter(&mut self, spec: &FilterSpec) -> Result<()> {
        let parent = self.tiles[self.focus].filter();
        let filter = Filter::with_spec(parent, spec)?;
        self.push_filter(filter)
    }

    /// Like `open_filter`, but always from the whole log, whatever tile is focused.
    pub fn open_root_filter(&mut self, spec: &FilterSpec) -> Result<()> {
        self.push_filter(Filter::with_spec(None, spec)?)
    }

    /// Adds a tile for `filter` and focuses it.
    pub(super) fn push_filter(&mut self, filter: Filter) -> Result<()> {
        if self.tiles.len() > MAX_FILTER_TILES {
            bail!("at most {MAX_FILTER_TILES} filter tiles per source (use :close)");
        }
        let tile = self.filter_tile(filter)?;
        self.tiles.push(tile);
        self.split.added();
        self.focus = self.tiles.len() - 1;
        Ok(())
    }

    /// A tile that shows what `filter` matches in this source.
    fn filter_tile(&self, filter: Filter) -> Result<Tile> {
        Ok(match &self.spec {
            SourceSpec::File(path) => Tile::filtered(path, filter, self.group.clone())?,
            // A command (or a merged timeline) has no file to scan: the filter starts from the
            // lines in memory. Rows of a merged timeline start with a source label, which is
            // shown but not searched.
            SourceSpec::Command(_) | SourceSpec::Stdin | SourceSpec::Merged => {
                Tile::stream_filtered(
                    filter,
                    self.group.clone(),
                    &self.tiles[0].snapshot(),
                    self.tiles[0].oldest_seq(),
                    self.tiles[0].label_cols(),
                )
            }
        })
    }

    /// Closes every filter tile, leaving the main tile. Returns how many were closed.
    pub fn close_filters(&mut self) -> usize {
        let closed = self.tiles.len() - 1;
        self.tiles.truncate(1);
        self.split.cleared();
        self.focus = 0;
        closed
    }

    /// Closes the focused filter tile. Returns `false` if the main tile is focused: it is the
    /// source itself and can't be closed on its own.
    ///
    /// Removing the tile drops it, which drops its channel. The scanner thread notices on its
    /// next send and stops by itself.
    pub fn close_focused(&mut self) -> bool {
        if self.focus == 0 {
            return false;
        }
        self.tiles.remove(self.focus);
        self.split.removed(self.focus - 1);
        self.focus -= 1;
        true
    }

    /// Filter tile `index` looks for `spec` instead of its own last condition; the conditions
    /// it was forked with stay. It keeps its place and its size, and its matches are found
    /// again.
    pub fn replace_filter(&mut self, index: usize, spec: &FilterSpec) -> Result<()> {
        let Some(old) = self.tiles.get(index).and_then(Tile::filter) else {
            bail!("no filter tile {index}");
        };
        let mut specs = old.specs();
        specs.pop();
        specs.push(spec.clone());
        let tile = self.filter_tile(Filter::from_specs(&specs)?)?;
        // Dropping the old tile stops its scanner.
        self.tiles[index] = tile;
        Ok(())
    }

    /// Closes filter tile `index` (1 and up: 0 is the main tile, which stays). The focus stays
    /// on the tile it was on, or moves to the one before a closed focused tile.
    pub fn close_filter(&mut self, index: usize) -> bool {
        if index == 0 || index >= self.tiles.len() {
            return false;
        }
        self.tiles.remove(index);
        self.split.removed(index - 1);
        if self.focus >= index {
            self.focus -= 1;
        }
        true
    }

    /// Moves filter tile `index` one place down (or up) among the filter tiles, with its size.
    /// Returns where it is now.
    pub fn move_filter(&mut self, index: usize, down: bool) -> Option<usize> {
        let other = if down {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        if index == 0 || other == 0 || other >= self.tiles.len() {
            return None;
        }
        self.tiles.swap(index, other);
        self.split.swapped(index - 1, other - 1);
        self.focus = match self.focus {
            focus if focus == index => other,
            focus if focus == other => index,
            focus => focus,
        };
        Some(other)
    }
}
