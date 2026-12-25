# Architecture

How tilog is put together, for someone about to change it: the core that reads logs, the app
layer that draws it and takes keys, and the rules the commands follow. Each module starts with
a `//!` comment that says what it is for; this page is the map between them.

## 1. The core: sources, tiles, reading

A source owns a `Log`: whatever reads it (a file, a command, standard input, or a merge of other
logs), the newest lines in a ring buffer, the command's state and a question `ssh` asks. Its tiles
only look at that log, through one `Lines` trait, and the overview draws the main tile of each
source: nothing that is drawn reads. A tile on its own is scroll position, marks and a filter's
matches; what needs the lines as well takes the two together, as a `TileRef` (to read) or a
`TileMut` (to move), which `Source::tile` and `Source::tile_mut` hand out.

Reading goes through one `LineSink` trait, whether it reads a file, a command or a pipe. A filter
tile is one of two kinds (`FilterView` scans the whole file on a thread,
`StreamFilterView` keeps the lines as they arrive); the tile only sees what both are, the
`Matches` trait in `tile/matches.rs`.

```mermaid
classDiagram
    direction LR
    class App {
        sources: Vec~Source~
        tab: usize
        selected: usize
        prompt: PromptState
        session: CurrentSession
        markers: Markers
        selection: MouseSelection
        grid: Grid
        resize: Resize
    }
    class Source {
        id: u64
        spec: SourceSpec
        log: Log
        tiles: Vec~Tile~
        focus: usize
        split: Split
        group: GroupRule
        members: Vec~u64~
    }
    class SourceSpec {
        <<enum>>
        File
        Stdin
        Command(ssh, docker, kube, cmd)
    }
    class Log {
        lines: RingBuffer
        feed: Feed
        status: Option~Status~
        asking: Option~Asking~
        pump(keep_older, fresh) bool
        load_older()
    }
    class Feed {
        <<enum>>
        Reader(path, Receiver~TailMsg~)
        Merge(Merger)
    }
    class TileRef {
        tile: Tile
        log: Log
    }
    class Tile {
        content: Content
        view: Viewport
        hscroll: usize
        layout: Layout
    }
    class Layout {
        look: Look(height, width, short, wrap)
        shown: Vec~String~
        rows: Vec~ScreenRow~
    }
    class Content {
        <<enum>>
        Main(window: Option~HistoryWindow~)
        Filter(FilterView)
        StreamFilter(StreamFilterView)
    }
    class Lines {
        <<trait>>
    }
    class Matches {
        <<trait>>
        filter()
        len(); kept()
        step(forward, anchor)
        entry_link(index) (Link, rows)
        current_rows()
        is_scanning(); is_limited()
    }
    class LineSink {
        <<trait>>
        line(offset, bytes) bool
    }
    class Command {
        <<enum>>
    }
    class Spec {
        names
        usage
        help
        takes: Takes
        build()
    }
    App "1" *-- "*" Source
    Source "1" *-- "1" SourceSpec
    Source "1" *-- "1..*" Tile : main + filters
    Source "1" *-- "1" Log : reads
    Log *-- Feed
    Log ..> Lines : lines()
    TileRef ..> Tile
    TileRef ..> Log : looks at
    Tile *-- Content
    Tile *-- Layout : lay_out(look)
    Content ..> Lines : lines(log)
    Content ..> Matches : matches()
    Matches --|> Lines
    Feed ..> LineSink : a thread feeds it
    Spec ..> Command : builds
    App ..> Command : execute()
```

`Spec` (the `SPECS` table) is the one place a command is described: parsing, the `:` menu, `?`,
the man page and Tab completion all read it.

### How lines get to the screen, and what that costs

- **Readers send batches.** The file, pipe and command readers hand their lines to a `Batcher`
  (`batch.rs`): up to 64 KiB or 1024 lines go as one `TailMsg::Lines`, and whatever is collected
  goes out as soon as the reader has nothing more buffered (a quiet log is not delayed). A channel
  holds at most 4 batches, so what waits for the screen is around 512 KiB a source.
- **Lines and input wake the loop** (`wake.rs`). The main loop sleeps on one `Inbox`. A small
  thread puts keys and the mouse there, and every `wake::channel` to the screen (lines, filter
  matches, ssh questions, the result of `Background` work) rings there when something is sent. Anything new
  that a thread tells the screen should go through such a channel.
- **The loop paces itself** (`app/pace.rs`). New lines are drawn at most every 100 ms, the first
  one after a quiet moment and all input at once. Nothing to do: it looks at the clock and at
  lines held back every 100 ms, so idle stays near zero.
- **Layout, then drawing.** `App::draw` first lays out the tiles on show (`App::lay_out`: which
  line, from which column, is on which row), then `App::render` draws with `&self`. Nothing in
  `app/ui` changes the app, and a click maps to a line through the same layout that was drawn.
- **A frame is one write**: the screen is drawn through a 256 KiB buffer (`app::screen`).
- **A file filter keeps about 10 bytes a match** (`entry_index.rs`): the offset and a 16-bit line
  count, with a running row sum every 64 entries; the first row of an entry is worked out from
  those.
- **A big file is only partly in memory**: its newest 10,000 lines, and up to 50,000 older ones
  while the view is paused. Everything else is read when it is needed. The main tile shows it
  through a `HistoryWindow` (up to 20,000 lines around a place, which moves on as you scroll), and
  a search that finds nothing in memory says what is left (`file_search::Beyond`). That, the
  errors of a whole file and `:report` are `Background` work (`background.rs`): on a thread of
  its own, stopped when nobody waits for it any more.
- **Readers of whole files use 64 KiB buffers** (`line::reader`), and line ends are found with
  `memchr`.

## 2. The app layer: boxes, keys, questions

`App` holds what is open and where the keys go. State that has rules of its own is a struct with
methods, so that the rules are in one place and `App` only says when:

- `CurrentSession` (`app/current_session.rs`): what the session is called, whether anything is
  unsaved, and the question before `:new` and `:load`.
- `Markers` (`app/marker/list.rs`): the markers, by name and in the order of their box, and the
  line the last jump to one marked.
- `MouseSelection` (`app/selection.rs`): what the mouse selects, the second click on a line, and
  how fast a tile scrolls while the mouse is held past its edge.
- `Overlays`, `Resize`, `PromptState` and `Pace` are the same for the boxes, the borders, the
  prompt and the drawing.

Everything a key or a click can open over the tiles is one stack, `App::overlays`: keys and
the mouse go to the box on top, the boxes are drawn from the bottom up, and closing one shows
the one under it again (the filters box opened from the sources box is simply on top of it).
The list boxes share their layout, their keys and their mouse; a box only says what its lines
are and what its own letters do.

```mermaid
classDiagram
    direction TB
    class App {
        overlays: Overlays
        pending: Option~Confirm~
        asked: Option~Confirm~
        here() usize
        press_again(Confirm, question) bool
        open_help()
    }
    class Overlays {
        open(Overlay)
        close(BoxKind)
        top() Option~BoxKind~
        kinds() Vec~BoxKind~
        sources_box() filters_box() ...
    }
    class Overlay {
        <<enum>>
        Help
        Sources(SourcesBox)
        Filters(FiltersBox)
        Markers(MarkersBox)
        Errors(ErrorsBox)
        Stats(StatsBox)
    }
    class ListBox {
        area; top; visible
        place(screen, width, header, lines, highlighted, top)
        mouse(MouseEvent) ListMouse
        render(frame, title, keys, header, lines)
    }
    class ListKey {
        <<enum>>
        Move(Step)
        Choose
        Close
        Help
        of(KeyEvent) Option~ListKey~
    }
    class Step {
        <<enum>>
        Down; Up; PageDown; PageUp; First; Last
        from(row, rows, page) usize
    }
    class ListMouse {
        <<enum>>
        Down; Up; Left; Right
        Click(line); Outside; Nothing
    }
    class Confirm {
        <<enum>>
        Quit(Instant)
        CloseSource(row)
        CloseFilter(row)
        RemoveMarker(row)
        RemoveAllMarkers
    }
    App *-- Overlays
    Overlays *-- "0..*" Overlay : bottom to top
    App *-- "0..1" Confirm
    Overlay ..> ListBox : sources, filters, markers, errors draw with
    ListBox ..> ListMouse
    ListKey *-- Step
```

| Part | File | What it gives every box |
|---|---|---|
| `Overlays` | `app/overlay.rs` | One order for keys, the mouse, drawing and Ctrl+C. A new box is one variant. |
| `ListBox`, `ListMouse` | `app/ui/list_box.rs` | Placement over the tiles, scrolling that keeps the highlight in view, the line under the mouse, the frame, a highlight to the right edge, Shift+wheel sideways. |
| `ListKey`, `Step` | `app/keys/list.rs` | `j k g G ↑ ↓ Home End`, Space/`b` a page, Enter, `q` Esc, `?`. |
| `Confirm` | `app/confirm.rs` | "press X again": the question, the red row, and forgetting it on any other key or a click. |
| `App::here()` | `app.rs` | The source a command or key is about. |
| `ListBox::scrolled` | `app/ui/list_box.rs` | A list without a highlight that only scrolls: the log volume box. |
| `number::count`, `thousands` | `number.rs` | `1 line` / `2 lines`, `1,234`, for the whole crate. |
| `App::window_text()` | `app/marker.rs` | The `all lines` / `last 30m` / range of a box that counts. |

A new list box therefore needs: a state struct, an `Overlay` variant, a function that places
its `ListBox`, its lines, and a key handler that matches `ListKey` first and then its own
letters.

## 3. Where things are

- **A command** is described once in `command/specs.rs` (the table) and carried out in
  `app/commands*.rs`.
- **What a source runs** is `spec/argv.rs` (its program and arguments) and `spec/shell.rs` (the
  scripts it sends over ssh); how its text is read is `spec.rs`.
- **The app tests** press keys and click through the helpers in `app/tests/mod.rs` (`key`,
  `press`, `type_text`, `mouse`, on a 120 by 30 screen).
- **`?` and the man page** are checked against each other: every command and every key in `?`
  must have its entry in `man/tilog.1`.

## 4. Rules the commands follow

- **Which source.** A command acts on the source of the tab that is open (`App::here()`; in a
  box, the box's source). On the overview a command that shows a summary (`:stats`,
  `:errors`) covers every source; one that changes or writes something (`:filter`, `:clear`,
  `:group`, `:offset`, `:edit`, `:close`, `:write`, `:report`) acts on the selected source.
  The filters box's `a` is the exception that proves it: it adds a filter over the whole log of
  the box's source and stays in the box, which `:filter` (it opens the tab and nests under the
  focused tile) doesn't, so the box routes its own `&` prompt.
- **Every source** is `-a`: `:filter -a`, `:follow -a`, `:pause -a`.
- **A session** is called one way everywhere: its name when it is in the sessions folder, else
  its file (`~/ops/watch.toml`), as `session::shown_name` makes it. The status line, `:save`
  from the menu and Tab after `:load` use it; only the messages name the file read or written.
- **A box** closes with `q`, Esc, or the key that opened it (`S`, `f`, `E`, `Ctrl+G`).
- **A command from the menu** that takes arguments waits for them, starting from what is
  usually changed: `:edit` the path, `:write` a suggested file name, `:save` the session.
- **Described once.** A command is one `Spec` in `command.rs`: its names, usage, help and what
  its argument is (`Takes`). Parsing, the `:` menu, `?`, the man page test and Tab completion
  all read it.
