#!/usr/bin/env python3
"""Generate the three macOS shortcut cards in assets/ (ReportLab and an embeddable CJK TrueType font)."""
import argparse
from pathlib import Path

from reportlab.lib.pagesizes import A4
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.pdfgen import canvas

SECTIONS = [
    (("GET AROUND", "浏览和设置", "瀏覽與設定"), [
        ("Command + N", "New document", "新建文档", "新增文件"),
        ("Command + Shift + N", "New note window", "新建笔记窗口", "新增筆記視窗"),
        ("Command + J", "Search your library", "搜索文档库", "搜尋文件庫"),
        ("Command + Option + B", "Show or hide sidebar", "显示或隐藏侧栏", "顯示或隱藏側邊欄"),
        ("Command + ,", "Open settings", "打开设置", "開啟設定"),
        ("Command + /", "View all shortcuts", "查看全部快捷键", "查看所有快速鍵"),
    ]),
    (("WRITE AND EDIT", "写作和编辑", "寫作與編輯"), [
        ("Command + B / I / U", "Bold / Italic / Underline", "粗体／斜体／下划线", "粗體／斜體／底線"),
        ("Command + K", "Add or edit a link", "添加或编辑链接", "新增或編輯連結"),
        ("Command + F", "Find in the document", "在文档内查找", "在文件內尋找"),
        ("Command + Shift + H", "Find and replace", "查找并替换", "尋找與取代"),
        ("Command + Z", "Undo", "撤销", "復原"),
        ("Command + Shift + Z", "Redo", "重做", "重做"),
        ("Command + Enter", "Toggle a task", "切换任务状态", "切換待辦事項狀態"),
        ("Tab / Shift + Tab", "Indent / Outdent", "增加／减少缩进", "增加／減少縮排"),
    ]),
    (("INSERT BLOCKS", "插入内容块", "插入內容區塊"), [
        ("/", "Open the insert menu", "打开插入菜单", "開啟插入選單"),
        ("Command + Option + 1–9", "Heading level 1–9", "一级至九级标题", "一至九級標題"),
        ("Command + Option + 0", "Body text", "正文", "內文"),
        ("Command + Option + A", "Insert a table", "插入表格", "插入表格"),
        ("Command + Option + C", "Insert a code block", "插入代码块", "插入程式碼區塊"),
    ]),
]

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("out", type=Path)
parser.add_argument("--cjk-font", default="/System/Library/Fonts/STHeiti Light.ttc")
args = parser.parse_args()
pdfmetrics.registerFont(TTFont("CJK", args.cjk_font))
args.out.mkdir(parents=True, exist_ok=True)

for i, (suffix, name, subtitle, shortcut_tip, library_tip) in enumerate([
    ("", "QingYu", "A quick reference for writing on your Mac",
     "Customize these shortcuts in Settings › Shortcuts.",
     "Find your library in Settings › Storage & Sync › Storage."),
    ("-zh", "轻羽", "Mac 写作快捷键速查",
     "可以在「设置 › 快捷键」中自定义这些快捷键。",
     "在「设置 › 存储与同步 › 存储」中查看当前文档库。"),
    ("-zh-tw", "輕羽", "Mac 寫作快速鍵速查",
     "可在「設定 › 快速鍵」中自訂這些快速鍵。",
     "在「設定 › 儲存與同步 › 儲存」中查看目前的文件庫。"),
]):
    def label(x, y, value, size=10, color="#222222", latin=False):
        pdf.setFont("Helvetica" if i == 0 or latin else "CJK", size)
        pdf.setFillColor(color)
        pdf.drawString(x, y, value)

    pdf = canvas.Canvas(str(args.out / f"qingyu-shortcuts{suffix}.pdf"), pagesize=A4, invariant=1)
    pdf.setTitle(f"{name} — {subtitle}")
    label(48, 776, name, 28)
    label(48, 750, subtitle, 12)
    y = 704
    for heading, rows in SECTIONS:
        label(48, y, heading[i], 10, "#536496")
        y -= 25
        for key, *labels in rows:
            label(48, y, key, latin=True)
            label(275, y, labels[i])
            y -= 20
        y -= 19
    label(48, 68, shortcut_tip, 9, "#666666")
    label(48, 52, library_tip, 9, "#666666")
    pdf.save()
