# Imagery and screenshots

For a product that stores pictures, the screenshot is the photograph. There is no
stock library, no illustration set, no render, and no photograph of a desk: the
only image the brand shows of itself is the interface, captured honestly.

That makes this document a production standard, not a mood. Every screenshot that
leaves the repository follows the numbers below, and the numbers come from the
same tokens as the interface.

Two forms carry the interface. A **capture** is the running app photographed by a
browser, and it is what the stores show. A **specimen** is the same window drawn
in SVG from those same tokens, and it is what the README and the site show,
because a page that loads in a second should not spend six megabytes on pixels it
will resample anyway. A specimen is not a photograph and must never pretend to be
one; it is the interface, redrawn at build time, in a file measured in kilobytes.

---

## 1. What may be photographed

| Allowed | Not allowed |
| --- | --- |
| The interface at 100% UI scale | A tilted or floating window |
| The interface on its own ground | A photograph behind the window |
| A crop of one component, at 2x | A 3D device frame, a laptop, a phone |
| A dark and a light capture of the same view | An inverted or recoloured capture |
| A specimen drawn from the shipped tokens | A trace, or a panel the app cannot render |
| A cursor, only when a drag is the subject | A hand-drawn cursor or a click ring |

No gradients are added to a screenshot, no glow, no reflection, no perspective.
The window is flat and parallel to the frame, always.

---

## 2. Capture

| Surface | Viewport | Scale | Ground |
| --- | --- | --- | --- |
| Desktop app | 1440 × 900 | 1x and 2x | `#0B0B0E` |
| Website | 1440 × 1000 | 1x and 2x | `#0B0B0E` |
| Documentation | 1440 × 1000 | 1x and 2x | `#F0F2F5` |
| Component crop | content + 24 px | 2x only | the surface it sits on |

The recipe is the one the build uses:

```text
chrome --headless=new --hide-scrollbars --force-device-scale-factor=1
       --window-size=<w>,<h> --screenshot=<absolute path> <file uri>
```

Wait two seconds before reading the file: Chrome writes the PNG after the command
returns. Capture at 1x, set `--force-device-scale-factor=2` for the retina copy,
never upscale a 1x file.

The app's own title bar is part of the picture: 48 px, with the traffic lights or
window controls the platform actually draws. A browser capture shows the viewport
only, with no tabs, no address bar, no bookmarks bar.

### Specimen

A specimen replaces a capture where weight matters: the README, a slide, a page
served over a phone connection.

```text
node scripts/build-readme-specimen.mjs      # writes docs/screenshots/*.svg
OMERA_SPECIMEN_LAYOUT=grid node scripts/build-readme-specimen.mjs   # the older grid shape, previews only
cp docs/screenshots/studio_dark.svg ../Omera-Website/assets/shots/studio-dark.svg   # the website serves the same files
```

| | Specimen |
| --- | --- |
| Size | 1440 × 900 canvas, no resampling, no `@2x` |
| Window | macOS: traffic lights at the leading edge, 10 px corner, no shadow in flow |
| Text | live `<text>`, token font with a system fallback; never outlined, never a picture of a word |
| Geometry | the shipped shell — 220 / 48 / 280 — and the 12 px gutter |
| Layout | the waterfall, since that is the studio's shape with captions off |
| Themes | dark and light share one set of coordinates, so the pair aligns to the pixel |
| Thumbnails | a few blocks of the content palette, composed for the file's own aspect; never a photograph of a placeholder |
| Edit | change the tokens or the script, then rebuild; never hand-edit the `.svg` |

The specimen drops chrome that carries no information (the window buttons of the
platform it is not running on, a menu that only repeats itself) and keeps
everything a reader uses to judge the product. It never adds a panel, a badge or
a number the app cannot produce.

The waterfall is drawn as bare tiles: the next release hides file captions by
default, so a specimen of that layout must not label them.

---

## 3. Shadow and edge

A screenshot that floats above a page takes one shadow and one hairline:

| | Value |
| --- | --- |
| Shadow | `0 18px 48px rgba(16, 16, 20, .28)` |
| Hairline | `1px solid` the surface rule: `#26262E` on dark, `#D5D9E0` on light |
| Radius | 10 px for a window, 8 px for a panel, 4 px for a chip |

A screenshot that sits in the page flow takes no shadow at all: it is cropped to
the content and separated by whitespace.

---

## 4. Annotation

Annotations are drawn in cyan because cyan is the system's action colour, and a
label is an instruction to look somewhere.

| Element | Light ground | Dark ground |
| --- | --- | --- |
| Rule or bracket | 2 px `#0E97A9` | 2 px `#35C9DC` |
| Callout dot | 6 px, same colour | 6 px, same colour |
| Arrow | 1.5 px, 8 px head | same |
| Label | JetBrains Mono 11 / 16, `#4B4B57` | JetBrains Mono 11 / 16, `#A9A9B8` |

Labels are lowercase except for a proper noun, one line, no box, no background, no
leader line longer than 40 px. The label sits outside the crop, never on top of the
content it describes. Amber is never used to annotate: amber means the thing is
kept, not that it is being pointed at.

---

## 5. Composition

- Crop to the content plus 24 px of surface. A screenshot with a wide band of empty
  ground reads as a mistake, not as breathing room.
- Keep the sidebar, the title bar and the inspector in their real proportions:
  220 / 48 / 280 px. A screenshot that crops the chrome teaches the wrong shell.
- One idea per image. If a caption needs "and", the image is two images.
- The minimum size is 320 × 200 px; below that, crop a component instead.
- Text inside a screenshot is real interface text, never lorem ipsum and never a
  paragraph typed to fill space.

---

## 6. Sample content

Demonstration data is fictional, plausible, and dull. It exists so the layout can
be judged, not the copy.

| Field | Use |
| --- | --- |
| Library path | `~/Pictures/omera` |
| Files | `0007.png` … `1240.png`, no dates |
| Prompt | one sentence from a real workflow, 12 words or fewer |
| Names, if any | initials, `A. Rivera`, `M. Okafor` |
| Counts | a number that divides evenly by the grid: 1,240; 12,480 |

Never capture a real home directory, a real user name, a licence key, an email
inbox, a browser tab strip, or a file that belongs to someone else. A path with
`C:\Users\<name>` in it is a defect, not a detail.

---

## 7. Files

| Surface | Size | Format | Name |
| --- | --- | --- | --- |
| Desktop | 1440 × 900 | PNG-24, 1x + 2x | `desktop-library-default@2x.png` |
| Desktop, README | 1440 × 900 | SVG, drawn from tokens | `docs/screenshots/studio_dark.svg` |
| Desktop, website | 1440 × 900 | SVG, the same file | `Omera-Website/assets/shots/studio-dark.svg` |
| Website | 1440 × 1000 | PNG-24, 1x + 2x | `website-hero@2x.png` |
| Docs | 1440 × 1000 | PNG-24, 1x + 2x | `docs-query@2x.png` |
| GitHub social | 1280 × 640 | PNG-24 | `github-social.png` |
| README header | 1280 × 320 | PNG-24 | `github-header.png` |
| Avatar | 460 × 460 | PNG-24 | `avatar.png` |
| Social post | 1080 × 1080 | PNG-24 | `social-post.png` |
| Slide | 1600 × 900 | vector, printed from HTML | — |

Names are lowercase, hyphenated, ASCII, and read as `surface-view-state`. The 1x
file drops the `@2x` suffix; nothing else changes between them.

Motion is delivered as MP4 (H.264, 60 fps, no audio, no letterbox) and kept under
eight seconds. No GIF: a GIF cannot be paused on the frame that matters.

---

## 8. Review

Five checks before a screenshot is committed:

1. Is the scale exactly 1x or 2x, with no resampling in between?
2. Is every sample path `~/Pictures/omera`, and every name invented?
3. Does the capture show the real chrome at 220 / 48 / 280?
4. Is there one annotation, and is it cyan rather than amber?
5. Would the image still make sense in the other theme, or does it depend on the
   dark ground to be legible?

A screenshot that fails any of these is re-captured, not retouched.

A sixth check applies to a specimen: does it still match the app? Rebuild it when
the shell, the grid, the inspector or a token changes. A stale specimen is worse
than no picture, because it is confidently wrong.
