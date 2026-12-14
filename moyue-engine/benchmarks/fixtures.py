"""Generate deterministic, shared benchmark inputs for both engines."""
import sys
from pathlib import Path
from zipfile import ZipFile, ZipInfo

PARAGRAPH = "春山与青草，秋月夜江河。正文测试中文与 English。"
XHTML = '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>{0}</title></head><body>{1}</body></html>'


def fixtures(directory):
    directory.mkdir(parents=True, exist_ok=True)
    epub = directory / "large.epub"
    with ZipFile(epub, "w") as archive:
        def add(path, content):
            archive.writestr(ZipInfo(path), content)

        add("mimetype", "application/epub+zip")
        add(
            "META-INF/container.xml",
            '<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">'
            '<rootfiles><rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/>'
            "</rootfiles></container>",
        )
        manifest, spine, toc = [], [], []
        for chapter in range(1, 101):
            name, title = f"ch{chapter}", f"第{chapter}章"
            add(
                f"OPS/{name}.xhtml",
                XHTML.format(title, f"<h1>{title}</h1>" + f"<p>{PARAGRAPH}</p>" * 220),
            )
            manifest.append(f'<item id="{name}" href="{name}.xhtml" media-type="application/xhtml+xml"/>')
            spine.append(f'<itemref idref="{name}"/>')
            toc.append(f'<li><a href="{name}.xhtml">{title}</a></li>')
        add(
            "OPS/nav.xhtml",
            '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
            '<head><title>目录</title></head><body><nav epub:type="toc"><ol>'
            + "".join(toc) + "</ol></nav></body></html>",
        )
        add(
            "OPS/book.opf",
            '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id">'
            '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">urn:moyue:bench</dc:identifier>'
            '<dc:title>双引擎性能样本</dc:title><dc:language>zh</dc:language></metadata>'
            '<manifest><item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>'
            + "".join(manifest) + "</manifest><spine>" + "".join(spine) + "</spine></package>",
        )
    txt = directory / "large.txt"
    with txt.open("w", encoding="utf-8", newline="\n") as output:
        chapter_text = (PARAGRAPH + "\n") * 880
        for chapter in range(1, 101):
            output.write(f"第{chapter}章\n")
            output.write(chapter_text)
    assert epub.stat().st_size > 1_500_000
    assert txt.stat().st_size > 5 * 1024**2


if __name__ == "__main__":
    fixtures(Path(sys.argv[1]))
