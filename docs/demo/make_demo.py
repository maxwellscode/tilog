#!/usr/bin/env python3
"""Records a short session of tilog and renders it as docs/demo.gif and the screenshots.

It runs the real program in a tmux server of its own (`tmux -L tilog-demo`, so no other tmux
is touched), on copies of the example logs that `examples/live.sh` keeps writing to, captures
the screen after every step, and draws each capture with Pillow.

    cargo build --release
    python3 docs/demo/make_demo.py

Needs: tmux, Python 3 with Pillow, and a monospace font (Menlo on macOS, DejaVu Sans Mono on
Linux; `--font` takes a path).
"""
import argparse, os, re, shutil, subprocess, sys, tempfile, time
from PIL import Image, ImageDraw, ImageFont

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SOCKET = "tilog-demo"
COLS, ROWS = 180, 48
SOURCES = ["example_spring_boot.log", "example_nginx_access.log", "example_nodejs_json.log",
           "example_postgres.log"]

# A calm dark palette for the 16 ANSI colors, and the default colors.
BG, FG = (30, 30, 46), (205, 214, 244)
ANSI = [(69, 71, 90), (243, 139, 168), (166, 227, 161), (249, 226, 175), (137, 180, 250),
        (245, 194, 231), (148, 226, 213), (186, 194, 222), (108, 112, 134), (243, 139, 168),
        (166, 227, 161), (249, 226, 175), (137, 180, 250), (245, 194, 231), (148, 226, 213),
        (205, 214, 244)]

def color256(n):
    if n < 16:
        return ANSI[n]
    if n < 232:
        n -= 16
        level = [0, 95, 135, 175, 215, 255]
        return (level[n // 36], level[n // 6 % 6], level[n % 6])
    v = 8 + (n - 232) * 10
    return (v, v, v)

# the window around it: its background, title and three buttons
WINDOW, TITLE = (24, 24, 37), (108, 112, 134)
DOTS = [(255, 95, 86), (255, 189, 46), (39, 201, 63)]

# ------------------------------------------------------------------ tmux
def tmux(*args):
    return subprocess.run(["tmux", "-L", SOCKET, *args], capture_output=True, text=True)

def keys(*names, literal=False):
    tmux("send-keys", "-t", "demo", *(["-l"] if literal else []), *names)

def capture():
    return tmux("capture-pane", "-t", "demo", "-p", "-e").stdout

# ------------------------------------------------------------------ ANSI to cells
SGR = re.compile(r"\x1b\[([0-9;]*)m")

def parse(screen):
    """Rows of cells (char, fg, bg, bold, dim) from the text of `tmux capture-pane -e`."""
    rows = []
    fg, bg, bold, dim, reverse = None, None, False, False, False
    for line in screen.split("\n")[:ROWS]:
        cells, pos = [], 0
        for m in SGR.finditer(line):
            cells += [(c, fg, bg, bold, dim, reverse) for c in line[pos:m.start()]]
            pos = m.end()
            codes = [int(c) if c else 0 for c in m.group(1).split(";")]
            i = 0
            while i < len(codes):
                c = codes[i]
                if c == 0: fg, bg, bold, dim, reverse = None, None, False, False, False
                elif c == 1: bold = True
                elif c == 2: dim = True
                elif c == 22: bold = dim = False
                elif c == 7: reverse = True
                elif c == 27: reverse = False
                elif c == 39: fg = None
                elif c == 49: bg = None
                elif 30 <= c <= 37: fg = ANSI[c - 30]
                elif 90 <= c <= 97: fg = ANSI[c - 90 + 8]
                elif 40 <= c <= 47: bg = ANSI[c - 40]
                elif 100 <= c <= 107: bg = ANSI[c - 100 + 8]
                elif c in (38, 48) and i + 1 < len(codes):
                    if codes[i + 1] == 5 and i + 2 < len(codes):
                        col = color256(codes[i + 2]); i += 2
                    elif codes[i + 1] == 2 and i + 4 < len(codes):
                        col = tuple(codes[i + 2:i + 5]); i += 4
                    else:
                        col = None
                    if c == 38: fg = col
                    else: bg = col
                i += 1
        cells += [(c, fg, bg, bold, dim, reverse) for c in line[pos:]]
        cells += [(" ", None, None, False, False, False)] * (COLS - len(cells))
        rows.append(cells[:COLS])
    rows += [[(" ", None, None, False, False, False)] * COLS] * (ROWS - len(rows))
    return rows

def blend(a, b, t):
    return tuple(int(x * (1 - t) + y * t) for x, y in zip(a, b))

class Renderer:
    def __init__(self, font_path, size):
        self.regular = ImageFont.truetype(font_path, size)
        try:
            self.bold = ImageFont.truetype(font_path, size, index=1)
        except Exception:
            self.bold = self.regular
        self.cw = round(self.regular.getlength("M"))
        asc, desc = self.regular.getmetrics()
        self.ch = asc + desc + 2
        self.pad, self.bar = 16, 34
        # every color used so far: the GIF keeps these as they are
        self.drawn = {WINDOW, TITLE, *DOTS}
        self.size = (COLS * self.cw + 2 * self.pad, ROWS * self.ch + 2 * self.pad + self.bar)

    def font(self, ch, bold):
        # Menlo Bold has no box-drawing or block characters: draw those with the regular face
        if bold and not ("\u2500" <= ch <= "\u259f"):
            return self.bold
        return self.regular

    def draw(self, screen):
        img = Image.new("RGB", self.size, WINDOW)
        d = ImageDraw.Draw(img)
        for i, c in enumerate(DOTS):
            d.ellipse([16 + i * 22, 11, 28 + i * 22, 23], fill=c)
        d.text((self.size[0] // 2, 17), "tilog", fill=TITLE, font=self.regular, anchor="mm")
        y0 = self.bar + self.pad
        for r, row in enumerate(parse(screen)):
            for c, (ch, fg, bg, bold, dim, reverse) in enumerate(row):
                f, b = fg or FG, bg or BG
                if reverse:
                    f, b = b, f
                x, y = self.pad + c * self.cw, y0 + r * self.ch
                if b != BG:
                    d.rectangle([x, y, x + self.cw, y + self.ch], fill=b)
                    self.drawn.add(b)
                if ch != " ":
                    if dim:
                        f = blend(f, b, 0.5)
                    d.text((x, y), ch, fill=f, font=self.font(ch, bold))
                    self.drawn.add(f)
        # the window's background behind the cells
        return img

# ------------------------------------------------------------------ the session
def record(binary):
    work = tempfile.mkdtemp(prefix="tilog-demo-")
    for name in SOURCES:
        shutil.copy(os.path.join(ROOT, "examples", name), work)
    writer = subprocess.Popen(
        [os.path.join(ROOT, "examples", "live.sh"), "90", "--rate", "7", "--dir", work, "-q"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    tmux("kill-server")
    tmux("new-session", "-d", "-s", "demo", "-x", str(COLS), "-y", str(ROWS),
         "-c", work,
         # a config and state of its own: the demo never reads or writes the user's
         f"env XDG_CONFIG_HOME={work} XDG_STATE_HOME={work} {binary} " + " ".join(SOURCES))
    frames = []  # (screen, seconds)
    stills = {}  # name: index of a frame kept as a screenshot

    def type_command(text):
        keys(":"); time.sleep(0.15)
        keys(text, literal=True); time.sleep(0.15)
        keys("Enter")

    def snap(seconds, wait=0.35):
        time.sleep(wait)
        frames.append((capture(), seconds))

    try:
        time.sleep(2.5)
        keys("t"); time.sleep(0.3)                  # short lines: four tiles side by side are narrow
        keys("x"); time.sleep(0.2)                  # a key that does nothing: the hint line again
        snap(2.2)                                   # the overview: four sources, all live
        stills["overview"] = len(frames) - 1
        type_command("marker deploy")               # :marker deploy, as a rollout starts
        snap(1.6, 0.6)                              # #deploy in the tab bar and in the logs
        keys("1"); snap(1.3)                        # one source on its own
        keys("&"); snap(0.5, 0.2)
        for ch in "ERROR":
            keys(ch, literal=True); snap(0.18, 0.1)
        keys("Enter"); snap(2.0, 0.8)               # a filter tile next to the live log
        keys("n"); snap(2.4, 0.5)                   # n: the main tile shows the first match...
        keys("n"); snap(2.4, 0.5)                   # ...and the next one, in its place
        stills["filter"] = len(frames) - 1
        keys("Tab"); keys("g"); snap(0.8, 0.4)
        keys("+", literal=True); snap(0.4, 0.2)    # + gives the filter tile more room
        keys("+", literal=True); snap(1.4, 0.2)
        keys(":"); snap(0.4, 0.2)
        for ch in "go":
            keys(ch, literal=True); snap(0.25, 0.1)  # the command menu narrows down
        snap(2.4, 0.3)                               # ...with examples to adapt
        keys("Escape")
        type_command("marker verify")                # the next phase of the rollout
        snap(1.2, 0.5)
        keys("C-g"); snap(3.0, 0.8)                  # Ctrl+G: lines, errors and warnings per tile
        keys("q")
        keys("E", literal=True); snap(2.6, 0.8)      # E: the errors since the start, by kind
        keys("q")
        keys("G"); time.sleep(0.3)                   # the live end, where the markers are
        type_command("markers"); snap(2.6, 0.5)      # :markers: every marker, Enter jumps to it
        stills["markers"] = len(frames) - 1
        keys("q"); keys("q"); snap(1.0, 0.5)         # back to the overview
        keys("S", literal=True); snap(2.6, 0.5)      # S: every source, its lines and state
        keys("q"); snap(1.2, 0.4)
    finally:
        writer.terminate()
        tmux("kill-server")
        shutil.rmtree(work, ignore_errors=True)
    return frames, stills

def shared_palette(images, drawn, size=96):
    """The colors that were `drawn` with, as they are, and the best few for the edges of the letters.

    Choosing all of them by how much of the screen they cover would turn the red of an error
    grey: it is only ever a few thin letters.
    """
    counts = {}
    for im in images:
        for n, color in im.getcolors(im.width * im.height):
            counts[color] = counts.get(color, 0) + n
    exact = sorted(drawn & set(counts))
    # every color once, however rare it is
    each = Image.new("RGB", (len(counts), 1))
    each.putdata(list(counts))
    rest = each.quantize(colors=size - len(exact), method=Image.Quantize.MEDIANCUT).getpalette()
    palette = Image.new("P", (1, 1))
    palette.putpalette([v for color in exact for v in color] + rest)
    return palette

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--bin", default=os.path.join(ROOT, "target", "release", "tilog"))
    ap.add_argument("--out", default=os.path.join(ROOT, "docs"))
    ap.add_argument("--size", type=int, default=14, help="font size of the GIF")
    ap.add_argument("--still-size", type=int, default=20, help="and of the screenshots")
    ap.add_argument("--font", default=None)
    args = ap.parse_args()
    font = args.font
    for candidate in ([font] if font else []) + [
            "/System/Library/Fonts/Menlo.ttc", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"]:
        if candidate and os.path.exists(candidate):
            font = candidate
            break
    else:
        sys.exit("no monospace font found: pass --font")
    frames, stills = record(args.bin)
    r = Renderer(font, args.size)
    images = [r.draw(screen) for screen, _ in frames]

    # one palette for all frames, so the colors do not flicker
    palette = shared_palette(images, r.drawn)
    small = [im.quantize(palette=palette, dither=Image.Dither.NONE) for im in images]
    os.makedirs(args.out, exist_ok=True)
    small[0].save(os.path.join(args.out, "demo.gif"), save_all=True, append_images=small[1:],
                  duration=[int(s * 1000) for _, s in frames], loop=0, optimize=True,
                  disposal=1)
    # stills for the README and the homepage
    sharp = Renderer(font, args.still_size)
    for name, index in stills.items():
        image = sharp.draw(frames[index][0])
        image.save(os.path.join(args.out, f"screenshot-{name}.png"), optimize=True)
    print("wrote docs/demo.gif and", len(stills), "screenshots,", len(frames), "frames")

main()
