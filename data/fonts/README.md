# Fonts

M PLUS Rounded 1c (Medium and ExtraBold), the font UmaGluer uses, from
[google/fonts](https://github.com/google/fonts/tree/main/ofl/mplusrounded1c). SIL Open Font
License 1.1, see `OFL.txt`. Copyright 2016 The Rounded M+ Project Authors.

Subset to Latin plus the symbols in the game data's names (★ ○ ◎ ♪ ∞ …) so the binary stays
small; egui's default fonts cover anything else. To regenerate (fontTools):

```sh
U="U+0020-007E,U+00A0-00FF,U+0152-0153,U+0391-03C9,U+2010-2027,U+2030-203A,U+2122,U+2190-2193,U+2200,U+2212,U+221E,U+2234,U+2264-2265,U+25CB,U+25CE,U+25CF,U+2605-2606,U+2661,U+266A,U+2713-2715,U+FF9F"
for w in Medium ExtraBold; do
  pyftsubset MPLUSRounded1c-$w.ttf --unicodes="$U" --layout-features='kern,liga' \
    --output-file=MPLUSRounded1c-$w.ttf
done
```

If new game data brings a name with another symbol, add it to `U`.
