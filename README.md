# EnglishBook 教师笔记 MCP

老师的 MCP 客户端在本机启动 Rust 程序，程序通过 HTTPS 调用远端 EnglishBook 后端。MCP 创建的批注与网页使用同一套数据，学生在教材页面刷新后即可看到。教材和备份文件由老师的电脑保存。

## 构建与连接

安装当前稳定版 Rust，在包含 `Cargo.toml` 的目录运行以下命令。Windows 生成 `target/release/englishbook-teacher-mcp.exe`，macOS 和 Linux 的文件名省略 `.exe`。

```powershell
cargo build --release --locked
```

将下面的配置加入能启动本地 stdio MCP 的客户端。替换命令路径、网站地址、账号及密码文件路径，然后重启客户端。地址填 EnglishBook 后端的 HTTPS 站点或反向代理前缀，例如 `https://school.example.org/englishbook`，程序会在其后拼接 `/api/...`。本机开发可使用 `http://127.0.0.1:3000`。

```json
{
  "mcpServers": {
    "englishbook-teacher": {
      "command": "C:\\path\\to\\englishbook-teacher-mcp\\target\\release\\englishbook-teacher-mcp.exe",
      "env": {
        "ENGLISHBOOK_BASE_URL": "https://school.example.org/englishbook",
        "ENGLISHBOOK_TEACHER_USERNAME": "teacher",
        "ENGLISHBOOK_TEACHER_PASSWORD_FILE": "C:\\Users\\Teacher\\.englishbook-password",
        "ENGLISHBOOK_DOWNLOAD_DIR": "C:\\Users\\Teacher\\Downloads\\EnglishBook"
      }
    }
  }
}
```

- `ENGLISHBOOK_TEACHER_PASSWORD_FILE` 指向仅当前用户可读取的 UTF-8 文本文件，内容为实际密码。也可由客户端的本地凭据配置提供 `ENGLISHBOOK_TEACHER_PASSWORD`。两种方式选一种。远端 `TEACHER_PASSWORD` 如果存的是 bcrypt 哈希，本机仍填写实际登录密码。
- `ENGLISHBOOK_TEACHER_USERNAME` 省略时使用后端配置的教师用户名。省略密码可以查询教材和公开批注。
- `ENGLISHBOOK_DOWNLOAD_DIR` 接受绝对路径。默认使用系统下载目录下的 `EnglishBook`，系统未提供下载目录时使用用户主目录下的 `EnglishBook`。文件会以唯一文件名保存。
- 首次执行写入或导出时会自动登录，也可先调用 `teacher_login`。`teacher_logout` 清除本地会话，此后重新写入前须调用 `teacher_login`。更换凭据后请重启 MCP。

在客户端调用 `backend_health` 检查连接，再调用 `teacher_login` 验证账号。远端需运行此项目的 Express API 并配置 PostgreSQL。

## 工具

| 操作 | 工具 |
| --- | --- |
| 检查后端和数据库 | `backend_health` |
| 查教材信息、下载教材 | `book_metadata`、`book_download_pdf` |
| 登录、查询登录状态、退出 | `teacher_login`、`teacher_session`、`teacher_logout` |
| 按页统计、筛选和搜索、按 UUID 读取 | `annotation_summary`、`annotation_list`、`annotation_get` |
| 创建文字便签、高亮、手绘 | `annotation_create_text_note`、`annotation_create_highlight`、`annotation_create_freehand` |
| 编辑、删除单条、清空指定页 | `annotation_update`、`annotation_delete`、`annotation_clear_page` |
| 撤销本次会话最近一次创建 | `annotation_undo_last_create` |
| 将全书批注导出为 JSON | `annotation_export` |

页码从 PDF 第 1 页开始。当前教材正文 p.1 是 PDF 第 10 页。坐标以 PDF 页面左上角为原点，`x` 和 `y` 分别按页宽和页高归一化，范围为 0 到 1。

例如，可以请客户端「在教材正文第 1 页靠上位置加一条图钉便签，写『请预习本单元词汇』」。对应的 `annotation_create_text_note` 参数如下。

```json
{
  "pageNumber": 10,
  "payload": {
    "x": 0.12,
    "y": 0.18,
    "content": "请预习本单元词汇",
    "variant": "pin"
  }
}
```

`annotation_list` 可同时传入 `pages`、`type`、`keyword` 和 `limit`。只传关键词会搜索全书的便签内容、高亮文字和评语。根据返回的 `nextOffset` 继续查询即可。

`limit` 默认 20，最大 200。可一次查询最多 1,000 个 PDF 页码，页码范围为 1 到 1,000，关键词最长 1,000 个字符。批注文字每个字段最多 16,000 个字符，每条高亮最多 1,000 个矩形，每条手绘最多 8,000 个坐标点。扩大后的页码和批注内容上限需要配套后端支持。

`annotation_update` 可单独更新颜色或透明度。编辑文字或位置时，先用 `annotation_get` 获取 `payload`，修改目标字段，再提交完整的同类型 `payload`。

`annotation_clear_page` 需要 `pageNumber` 和 `confirm: true`。本次会话最多保留最近 100 条创建记录，可从最近一条开始逐条撤销。退出登录或关闭程序会清除撤销记录。

HTTP 连接超时为 20 秒，每次请求（含下载和 JSON 导出）的总超时为 180 秒。若 MCP 客户端设有单独的工具调用超时，也需要给大文件操作留足时间。
