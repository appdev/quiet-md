---
tags: [示例, markdown]
---

# 一個普通的 Markdown 文件

這一頁是文檔文件夾里一個普通的 `.md` 文件，任何 Markdown 編輯器都能打開。輕羽原地編輯它：上面的 front matter，以及你沒改動的行的空行和寫法，都原樣保留。

## 列表

- 標題以 `#` 開頭
- 列表以 `-`、`*` 或 `1.` 開頭
  - 縮進可以嵌套
- [x] 任務列表是 GFM 擴展
- [ ] 試著勾選這一項

> 引用以 `>` 開頭。

## 代碼

```python
def greet(name):
    return f"你好，{name}！"
```

## 圖表

語言寫成 `mermaid` 的代碼塊會畫成圖，和 GitHub、Obsidian 一樣。文件里它仍是一個普通的代碼塊，在不畫 Mermaid 的編輯器里顯示為代碼。

```mermaid
flowchart LR
    A[用 Markdown 寫] --> B{需要圖嗎？}
    B -- 需要 --> C[加一個 mermaid 代碼塊]
    B -- 不需要 --> D[繼續寫]
```
