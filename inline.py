"""Put the style sheets and scripts inside index.html, so the page never shows half loaded.

Edit the .css and .js files, then run: python3 inline.py
"""
import pathlib
import re

root = pathlib.Path(__file__).parent
index = root / "index.html"
page = index.read_text()


def style(match):
    name = match["link"] or match["file"]
    return f'<style data-file="{name}">\n{(root / name).read_text().strip()}\n</style>'


page = re.sub(
    r'<link rel="stylesheet" href="(?P<link>[^"]+)"\s*/?>|<style data-file="(?P<file>[^"]+)">.*?</style>',
    style, page, flags=re.S)

tag = r'[ \t]*<script (?:defer src|data-file)="([^"]+)">.*?</script>\n?'
names = list(dict.fromkeys(re.findall(tag, page, flags=re.S)))
page = re.sub(tag, "", page, flags=re.S)
scripts = ""
for name in names:
    code = (root / name).read_text().strip()
    assert "</script" not in code, name
    scripts += f'<script data-file="{name}">\n{code}\n</script>\n'
head, end = page.rsplit("</body>", 1)
index.write_text(head.rstrip() + "\n" + scripts + "</body>" + end)
