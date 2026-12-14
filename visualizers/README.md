# Gleam visualizers

The gallery Gleam shows under **Now Playing › More Visualizers**.

## Making one

A visualizer is a `.gleamviz` file: JSON with `id`, `name`, `author`, `version`, `description` and `code`. A plain `.js` file with `// @name` lines at the top works too: use **Add from File…** in Gleam.

The code calls `gleam.visualizer({ setup, draw })`:

- `setup({ canvas, width, height, dpr })` runs once, and again when the size changes (unless you give a `resize` function).
- `draw(frame)` runs every screen refresh. `frame` contains:
  - `bands`: 64 values from 0 to 1, from low frequencies to high.
  - `wave`: 512 samples from -1 to 1.
  - `level` (0 to 1) and `beat` (true on a beat).
  - `playing`, `position`, `time`.
  - `bpm` and `key`: from Encore DJ analysis.
  - `track`: `title`, `artist`, `album`.
  - `colors`: `accent`, `light`, `skin`.
  - `width`, `height`, `dpr`.

Use a 2D canvas or WebGL.

Visualizers run in a sandbox: they can draw, but they can't reach the network, your files or Gleam itself.

To add one to the gallery, put its `.gleamviz` file here and list it in `index.json`.
