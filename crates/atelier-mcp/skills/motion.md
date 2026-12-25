# Animate from key poses

Start with the few poses that define the action. For a jump, place the crouch,
takeoff, apex and landing. Put separately moving parts on their own layers.
Preview the loop before adding more keys. Add a key only when you can name
the beat it fixes, such as a late wingbeat or a foot sliding at contact.

Use `atelier apply` or MCP `doc_apply`. Each `repeat.motion` track sets one
integer argument on every redraw. The original pixels stay crisp. Draw a new
silhouette yourself when a part changes shape.

```json
{
  "ops": [
    {"name":"doc_new","arguments":{"name":"Hop","width":16,"height":16}},
    {"name":"doc_frame","arguments":{"op":"add","count":7}},
    {
      "name":"doc_paint_grid",
      "arguments":{"layer":0,"frame":0,"x":6,
        "legend":{"X":"#ffd166"},"rows":[".X.","XXX",".X."]},
      "repeat":{"count":8,"step":{"frame":1},
        "motion":{"y":{"keys":[[1,12],[4,2],[7,12]],"gravity":[1,4,7]}}}
    }
  ]
}
```

- Keys are sorted `[iteration, absolute value]` pairs. Iterations start at
  zero, even if the first frame is later. The curve wraps back to the first
  key. Equal adjacent values hold a pose. Use `step`, `values` or `curves`
  on other fields. Use `values` for discrete changes like blinks.
- Begin with plain interpolation. Add `gravity` for a free flight between
  three consecutive keys. Give their iteration numbers, with an apex halfway
  between takeoff and landing and both ends at the same height.
- Try `"spring":{}` on a trailing part like a scarf. It follows the curve
  and can miss or overshoot keys. Keep planted feet and hits unsprung.
  Stiffness defaults to 0.35 and damping to 0.65. Both accept 0.01 through
  1. Increase damping to reduce wobble.

Use `--dry-run --image-out poses.png` or set `dry_run` and `preview` to true
for a contact sheet. Check contact frames, clipping and the last-to-first
transition. Save a `doc_checkpoint action=save` before changing an existing
animation. Keep the source pass for retiming. Exported recipes store the
individual edits.
