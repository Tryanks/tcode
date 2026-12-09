"""Build the iOS SVG text face from Noto Sans SC Regular.

Usage: python3 subset.py /path/to/NotoSansSC-Regular.otf
Requires fonttools. Keeps ASCII, Latin-1, general punctuation, CJK symbols,
fullwidth forms and every character GB2312 encodes.
"""
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

codepoints = set(range(0x20, 0x7F)) | set(range(0xA0, 0x100))
codepoints |= set(range(0x2000, 0x2070)) | set(range(0x3000, 0x3040))
codepoints |= set(range(0xFF00, 0xFFF0))
for lead in range(0xA1, 0xF8):
    for trail in range(0xA1, 0xFF):
        try:
            codepoints |= {ord(c) for c in bytes([lead, trail]).decode('gb2312')}
        except UnicodeDecodeError:
            pass

font = TTFont(sys.argv[1], recalcTimestamp=False)
options = subset.Options()
options.recalc_timestamp = False
options.layout_features = ['*']
subsetter = subset.Subsetter(options=options)
subsetter.populate(unicodes=codepoints)
subsetter.subset(font)
font.save(Path(__file__).parent / 'NotoSansSC-GB2312.otf')
