#!/usr/bin/env python3
"""Документ и таблица для проверки офиса без чужих библиотек. С --check: что в них стало после работы."""

import re
import sys
import zipfile
from pathlib import Path

RELS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006"
W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
X = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
MAIN = "application/vnd.openxmlformats-officedocument"


def package(path: Path, main: str, kind: str, parts: dict[str, str], types: str = "") -> None:
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("[Content_Types].xml", f'<?xml version="1.0"?><Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{main}" ContentType="{MAIN}.{kind}.main+xml"/>{types}</Types>')
        z.writestr("_rels/.rels", f'<?xml version="1.0"?><Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{RELS}/officeDocument" Target="{main}"/></Relationships>')
        for name, text in parts.items():
            z.writestr(name, '<?xml version="1.0" encoding="UTF-8"?>' + text)


def make(folder: Path) -> None:
    lines = ["Отчёт за январь", "В январе мы открыли новый офис и наняли трёх сотрудников.", "Продажи выросли на двенадцать процентов по сравнению с декабрём, в основном благодаря повторным заказам."]
    body = "".join(f"<w:p><w:r><w:t>{line}</w:t></w:r></w:p>" for line in lines)
    package(folder / "Отчёт.docx", "word/document.xml", "wordprocessingml.document", {"word/document.xml": f'<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>'})
    table = [("Статья", "Январь", "Февраль"), ("Аренда", 120000, 120000), ("Зарплата", 450000, 470000), ("Реклама", 30000, 55000)]
    rows = "".join(
        f'<row r="{r}">' + "".join(
            f'<c r="{"ABC"[c]}{r}"><v>{v}</v></c>' if isinstance(v, int) else f'<c r="{"ABC"[c]}{r}" t="inlineStr"><is><t>{v}</t></is></c>'
            for c, v in enumerate(row)
        ) + "</row>"
        for r, row in enumerate(table, 1)
    )
    package(
        folder / "Расходы.xlsx", "xl/workbook.xml", "spreadsheetml.sheet",
        {
            "xl/workbook.xml": f'<workbook xmlns="{X}" xmlns:r="{RELS}"><sheets><sheet name="Расходы" sheetId="1" r:id="rId1"/></sheets></workbook>',
            "xl/_rels/workbook.xml.rels": f'<Relationships xmlns="{PKG}/relationships"><Relationship Id="rId1" Type="{RELS}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>',
            "xl/worksheets/sheet1.xml": f'<worksheet xmlns="{X}"><sheetData>{rows}</sheetData></worksheet>',
        },
        f'<Override PartName="/xl/worksheets/sheet1.xml" ContentType="{MAIN}.spreadsheetml.worksheet+xml"/>',
    )


def check(folder: Path) -> None:
    with zipfile.ZipFile(folder / "Отчёт.docx") as z:
        text = " ".join(re.findall(r"<w:t[^>]*>([^<]*)", z.read("word/document.xml").decode()))
    assert "Продажи выросли на 12%." in text and "повторным" not in text, text
    print("офис: правка помощника сохранена в файле")


if __name__ == "__main__":
    check(Path(sys.argv[2])) if sys.argv[1] == "--check" else make(Path(sys.argv[1]))
