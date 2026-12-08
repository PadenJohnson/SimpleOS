# fonts: Noto Sans, Noto Serif and Noto Sans Math

The fonts Solon draws all its text with, built into the kernel: Noto Sans (the desktop and
apps) and Noto Serif (documents), each in regular, bold, italic and bold italic, and a part
of Noto Sans Math for the symbols those two don't have (∑ ∫ √ ≤ ≥ ≠ ∞, arrows, ⌈ ⌉ and
the like): wherever text asks for one of them, it's drawn from this font. By Google, under
the SIL Open Font License; see [OFL.txt](OFL.txt).

`NotoSansMath-Symbols.ttf` is `NotoSansMath-Regular.ttf` (google/fonts, ofl/notosansmath)
cut down to the symbol blocks with fontTools:

    pyftsubset NotoSansMath-Regular.ttf --unicodes="U+2032-2037,U+2100-214F,U+2190-21FF,U+2200-22FF,U+2300-23FF,U+25A0-25FF,U+27C0-27FF,U+2900-2AFF" \
        --layout-features='' --no-hinting --desubroutinize --name-IDs='*' --name-legacy \
        --drop-tables+=MATH,GSUB,GPOS,GDEF --output-file=NotoSansMath-Symbols.ttf

(117 KB instead of 1 MB.)
