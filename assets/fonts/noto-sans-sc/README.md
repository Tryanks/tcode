# SVG text on iOS

NotoSansSC-GB2312.otf is Noto Sans SC Regular
(https://github.com/notofonts/noto-cjk/blob/165c01b46ea533872e002e0785ff17e44f6d97d8/Sans/SubsetOTF/SC/NotoSansSC-Regular.otf)
cut to ASCII, Latin-1, punctuation, CJK symbols, fullwidth forms and the GB2312
character set. OFL.txt covers it.

Regenerate with `python3 subset.py /path/to/NotoSansSC-Regular.otf` using
fonttools.

iOS ships Simplified Chinese only in PingFangUI.ttc, whose glyphs are in an
`hvgl` table that resvg cannot outline, so SVG `<text>` on iOS draws Chinese
from this face instead (#1242).
