# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com),
and versions follow [Semantic Versioning](https://semver.org).

## [Unreleased]

The first public version.

### Added

- Sources: files, standard input (`kubectl logs -f pod | tilog`), `ssh:host:/path`, `docker:name`,
  `kube:pod`, `cmd:...`, compressed files (`.gz`, `.xz`, `.zst`, `.bz2`; over ssh too, unpacked here),
  named pipes and `<(command)`, and docker or kubectl on another host over ssh
  (`ssh:host:docker:name`), or any command there (`ssh:host:cmd:journalctl -f`).
  A command's standard error is shown with its output, and `cmd:zsh -ic myalias` runs an alias.
  Named sources in `~/.config/tilog/config.toml`.
- A file that does not exist yet is waited for, as `tail -F` does, and the tile says so, also
  over ssh. A remote file that may not be read says that too. A last line without a line
  ending is shown as far as it was written, also over ssh and from a pipe.
- Tabs per source and an overview; a merged timeline of several sources by timestamp; saved sessions.
- A filter tile per source, live and file-backed, with whole entries for stack traces; `n` / `N`
  step through its matches and the main tile shows each one in its place in the file.
- A double click on a line copies it with the lines that belong to it (a stack trace), in full
  even when lines are drawn short; `c` (or `:copy`) does the same for the line `n` / `N`, `]` or
  a jump marked.
- The `:` menu lists the commands by topic: sources, looking at a log, time, keeping what you
  found, and tilog itself. Each says what it does with a verb, and its key in brackets (`(S)`,
  `(Ctrl+G)`). `:search` is `/` in the menu; `:highlight` and `:hl` still work.
- One rule for searches and filters: smart case (`error` finds `ERROR`, `Error` only `Error`),
  `-r` for a regex and `-i` to ignore case, in `/`, `:search`, `&` and `:filter` alike. Only
  filters take `-a` (every source) and `-v` (without the text).
- Prompt history: Up and Down (or Ctrl+P and Ctrl+N) bring back earlier searches, filters and
  commands.
- The matches box of Tab shows the folder it lists (the sessions folder for `:load` and `:save`).
- `tilog --continue` opens what was open when tilog last quit; `:new` starts empty. `:new` and
  `:load` first ask `save current session? (y/n, Esc cancels)` when there are unsaved changes.
  Quitting doesn't ask: when what was open is in no session, tilog says so in the shell after
  it quits, with `tilog --continue` to bring it back.
- The Sources box (`S` or `:sources`): every source with its lines, rate and state; open, add,
  change the path of (`e`, or `:edit`), close (`d d`) and reorder (`J` / `K`) sources. `:edit`
  keeps the filters, sizes and clock offset of the source. A command typed there is about the
  highlighted source.
- Short lines with `t` (lines are drawn in full by default): a timestamp shows its time of day,
  Spring Boot and Tomcat lines leave out process id, thread and package, and JSON and logfmt
  lines read as time, level and message. Search and filters always use the full lines. Sessions
  and `--continue` keep the choice.
- `w` wraps long lines onto the rows below (indented, so they don't read as lines of their own);
  by default they are cut at the edge and `h` / `l` scroll sideways.
- `:sync`: every other source shows the moment of the marked line, clock offsets included.
- On the overview, `]` / `[` go on from the errors of one source to those of the next.
- The sources box shows each source as its path, with the name first only when the path doesn't
  hold it.
- `:close` takes a source (tab number or name); Tab puts in the one that would close.
- `:write` suggests a file name (source, filter and time), and says `1 line`, `1,234 lines`.
- `:clear` always empties the view, so only new lines show; `:close filters` closes the filter tiles.
- `:add` takes wildcards in the file name: `:add /var/log/nginx/*.log`.
- `:offset` rebuilds the merged timeline at once instead of waiting for the next `:merge`.
- `#` jumps to the newest marker, and pressed again to the one before it.
- The scroll bar has a `#` where each marker is, so it shows how far back the deploy was.
- `:offset` counts for markers too: `:stats #deploy` and the others start at the same moment in a
  log written in another time zone. The tile's title shows it next to
  `follow` (`offset -1h`); the merged timeline's says `▸ 2 offsets`, and a click lists them.
- A marker set at a typed time (`:marker deploy 08:16`) and one set now are on one clock, the tab
  bar's: `:markers` has them in the right order with the right gaps. In a log with an `:offset`,
  the box also shows each marker's time as that log writes it.
- Markers work in the merged timeline as in any tab, and its times are on one clock there: the
  offsets of its sources are counted in.
- `Ctrl+G` / `:stats [30min]`: a box with the lines and bytes of every tile of the tab, of all
  lines or of the last 30 minutes by their timestamps, with a bar for each filter's share of the
  log (like `git show --stat`). `r` re-evaluates; `f` follows the log, counting again every 3
  seconds while new lines come in; following `:stats #deploy`, the title says how long ago the
  marker was set (`+7m 12s`). The `span` column is the time from the oldest to the newest line. Next to the whole log, a filter says what a kind of log line
  costs in storage. It counts the error and warning lines too (a stack trace with its entry),
  and they are the red and orange start of each bar (none is a gray `0`). The box is as wide as its longest name
  needs.
- `E` / `:errors [24h]`: the error entries of the source (every source on the overview) by
  kind, the most frequent first, with how many and the first and last time. Ids, counts and
  other words with a digit are read as `#`, so `Payment failed for order 10501` and `...10502`
  are one kind; the exception under an entry is part of its kind. Same windows as `:stats`;
  Enter opens a filter tile for just these entries (`<errors> + Payment failed for order`), on the
  whole log whichever tile is focused. In a log without
  times each line is an entry of its own.
- `tilog --report SOURCE`: a summary of the whole log, for the weekly review: its lines,
  warnings and errors by kind (as `E` groups them), with their first and last time. It reads
  the log once and keeps only counts, so a log of any size is read to the end. `--rotated 7`
  reads the older logrotate files first (`app.log.7.gz` ... `app.log.1`), `--since 7d` and
  `--until` take part of it, `-o FILE` writes it to a file. Over ssh it runs `cat` and
  `gzip -dcf` on the host.
- `#deploy..` and `08:10..`, a range open at its end, mean from that moment on, as `#deploy`
  does, in `:stats`, `:errors`, `:write` and `:report`.
- Back on the overview, the source whose tab was open is selected, so `:report`, `:close` and
  Enter act on it.
- The hint line says `E errors` when there is room for it.
- In an access log, an error's kind is the request and its status, not the user agent after it.
- `E` on the overview says which sources each kind of error is in (by tab number), and Enter
  filters only there: in the tab of the one source, or on each of several. A merged timeline's
  errors are no longer counted a second time.
- In a JSON log, an error's kind is its message and the error's message (or the request and its
  status), with its time, not the fields after the timestamp.
- A marker that is not of today is shown with its date. In a narrow tile a note in the title, such
  as `live only`, is shown whole or not at all.
- On a narrow screen the tab bar keeps the names readable: the marker gives way to them.
  A tile's number on the overview is never cut off.
- A merged timeline is named `<merged>` in its tab, as it is no file of that name; its title
  and `:sources` say which tabs it is made of: `<merged 1 2 4>`.
- The help (`?`) and `tilog --version` say which commit it was built from, if the build knows.
- `:new deploy-0322` starts a session of that name, which `:save` then keeps; the status line
  says the session's name, or `unnamed session`.
- `:edit` on the merged timeline starts from its tabs (`1 3`) and builds it again from the tabs
  given, with its filters.
- The errors box scrolls like a tile: `Space`/`b` a page, `d`/`u` half of one, the wheel, and a
  click to choose a kind (a second click filters for it); `h`/`l` scroll a long kind sideways.
- A session is called one way everywhere: by its name when it is in the sessions folder, else by
  its file (`~/ops/watch.toml`). The status line, `:save` picked from the menu (it starts from the
  session that is open, easy to rename or move) and Tab after `:load` all use it; `:load prod`
  and `:save` say which file they read or wrote.
- `:filters` (or `f` in the sources box): the filter tiles of a source in a box, with what each
  looks for, its matches and whether it reads the whole log. As in the sources box: Enter focuses
  one in its tab, `a` adds one, `e` changes what it looks for in its place, `d d` closes it and `J`/`K` move
  it.
- "Every source" is `-a` everywhere: `:follow -a` and `:pause -a`, as `:filter -a` (it was
  `:follow all`).
- The log volume box scrolls when it has more rows than fit (the keys of every box, and the
  wheel); before, the rows past the bottom were cut off.
- Every box moves as `less` does: `Space`/`b` page in the sources, filters and markers boxes
  too, and `?` shows the help from any box. A box closes with the key that opened it, so `f`
  closes the filters box as well.
- The wheel with Shift scrolls the errors box sideways, as it does a tile; `?` and the man page
  say so.
- Without color (`NO_COLOR`): the follow / paused label and the scrollbar of an unselected tile
  are no longer dimmed into unreadability, a line grabbed for resizing is bright instead of a
  reverse video bar, and an error on the status line is bold.
- The prompt edits as a shell does: Ctrl+W (or Alt+Backspace) deletes back to the last `/` or
  space, Ctrl+U and Ctrl+K to the start and the end, Ctrl+A/Ctrl+E and Home/End move there.
- `:load` and `:save` take a file anywhere as well as a name (`:load ops/deploy-watch.toml`), so
  a team can keep a session in its repository; Tab completes session files there. The matches
  box's title is the folder it lists: ` ~/.config/tilog/sessions `.
- `#` lists the markers in `:errors` and `:report` too. What each command takes is part of the
  command table, so a new command that takes a time gets the list without being added to it.
- `:report [7d] [file]` writes that report for the tab's source to a file, on a thread of its
  own while the screen goes on; the status line says when it is written.
- `:rotated [7]` (and `--rotated 7`, or `rotated = 7` on a named source in the config): a file
  or an `ssh:` file reads the end of its rotated files first, then follows the log, so just
  after a rotation the end of yesterday is still there. Sessions keep it.
- `:marker deploy` sets a named moment, such as a phase of a rollout (`:marker deploy 08:16` at
  a time of the log; a bare `:marker` is called `marker`). Written `#deploy`, it stands where a
  time could: `:goto #deploy`, `:stats #deploy`, and for a phase `:stats #deploy..#verify` and
  `:write #deploy..#verify deploy.txt`; plain times work as well, `:write 08:10..08:40 incident.txt`,
  and the log volume box shows the time of each marker. On the overview, `:goto #deploy` (and `:goto 08:16`)
  moves every source there, with their clock offsets. The tab bar shows the newest one next to the clock,
  `#deploy +4m 12s`, and a click on it switches to the time it was set. `:marker clear deploy`
  removes one, `:marker clear` all. Sessions and `--continue` keep them until they are cleared.
  After a `#`, the names are listed as you type, newest first, each with its time beside it;
  Tab completes them, Enter runs the line once the name is typed out. In the log, the line where a marker is (the first at or
  after its time) carries `#deploy` at its right edge, so the phases show while scrolling.
- `:markers` lists the markers, for example the phases of a rollout, as a line of time like
  `git log --graph`: the latest at the top, and between two the time from one to the next.
  Above a marker set live, `now` says how long the phase that is on has been going.
  `Enter` (or a click) jumps to one, as `:goto #deploy` does, `a` adds one, `s` opens `:stats #deploy` to run or adapt,
  `d d` removes one and `D D` all of them.
- A mouse selection held past the edge of a tile scrolls it on, faster the longer it is held, so
  a line wider than the tile, or more lines than fit, can be copied whole.
- The help is in sections (moving, finding, commands, tiles and tabs), and its border says where
  you are and that `Space` / `b` page; the mouse wheel scrolls it.
- Whatever is selected or stands out (the active tab, the selected row of a list, the frame of
  the selected tile, a tile's `follow` / `history` label) is bold with its own colors from the
  fixed palette, so it reads well on any terminal theme. `paused` stays plain yellow, quieter
  than `follow`. The labels are lowercase, so they read a size smaller than the tile's title.
- The line between two tiles under the mouse (or being dragged) is blue, so it reads as
  something to grab, not as a selected frame. A scrollbar on that line keeps its own look.
- The tab bar shows only `tilog`; the version is at the top of `?` and in `tilog --version`.
- The hint line says the same way round in every state: what is on (`/nio (Esc clears)`), its keys,
  then `: command · ? help · q back`. A box's keys are in its own border only.
- `clock = "local"` in the config shows the clock in the tab bar in the machine's own time zone
  (`15:56:04 CET`) instead of UTC, for logs written in local time.
- The `:` prompt no longer flickers while lines stream in: the cursor is hidden while a frame is
  written, and each frame is drawn at once in terminals that support synchronized output.
- In WSL, a mouse selection is copied with Windows' `clip.exe` (found on the `PATH` or under `/mnt/c`), so it can be pasted in Windows.
  When only the terminal can be asked to copy, the message says so and how to select instead.
- Tiles can be resized, in a source tab and on the overview: drag a border with the mouse, or
  `+` / `-` / `=`. Where two lines cross, a drag moves both. Sessions keep the sizes of a
  source tab.
- Exclude filters: `&!text` or `:filter -v text` keep the entries without the text.
- Colors and other terminal escape sequences in the logs are removed as lines are read.
- Search with highlight, `]` / `[` between error lines, `:goto` a line, a time or a step back or ahead in time (`-5m`, `+30s`), `:write` lines to
  a file, `:pause` and `:follow` for one tile or all.
- `/`, `n`/`N`, `]`/`[`, `E`, `g` and `:goto 1200` cover the whole file, not only the lines that are loaded,
  and scrolling up gets to its start. A search or a count of a very big file runs while the
  screen goes on; Esc stops a search.
- When nothing is found it says where it looked: `boom is not in this filter: Tab to the log, then n`.
  A line that is not there is not jumped to: `no line 99: there are 60 lines`.
- Reconnect with backoff for dropped commands; docker, kubectl and a file over ssh catch up on
  what was missed, without repeating lines. A `tail` that is killed on the host counts as a
  dropped connection too. Log rotation (also `copytruncate`), a source limit of nine.
- A filter keeps the matches it had found when the log is rotated or emptied.
- Pasted text is text: it goes into the open prompt, on one line, and never runs as keys.
- A closed terminal or `kill` stops the commands tilog started, as `q` does. Ctrl+C quits when it
  is pressed twice.
- SSH login questions (password, passphrase, code, host key) answered in the tile of the source.
  A password is kept in memory for a reconnect, and only for the question it was typed for.
- Level coloring for common formats (Java, logfmt, JSON, nginx, klog, ...), configurable in TOML;
  `NO_COLOR` is honored. Mouse selection and copy.
- A manual page (`man/tilog.1`), which the program carries: `tilog --print-man`.
- A small binary (about 3 MB) with bounded memory: lines are cut at 64 KiB, a source holds at most
  32 MiB of text, and the screen is only redrawn when something changed.
- Faster with big logs: a log piped in or a source catching up loads about 5 times as fast, and a
  new line shows at once instead of up to 100 ms later (lines travel in batches and wake the
  screen, which draws them at most 10 times a second while keys are answered at once); a filter
  over a big file is twice as fast and keeps its matches in 10 bytes each instead of 16;
  `--report` is 1.5 times as fast; a frame goes to the terminal in one write.
