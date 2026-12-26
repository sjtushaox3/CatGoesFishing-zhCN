# CatGoesFishing-zhCN（小猫钓鱼 Steam 最新版开源汉化补丁）

适配 **Steam 最新 60 FPS 性能补丁版（Build `15262279`，YYC x64）** 的开源、零原文件修改简体中文汉化补丁。

> **为什么需要这个项目？**
> 2024 年 8 月《Cat Goes Fishing》推送 60 FPS 性能优化更新后，改用 GameMaker **YYC（YoYo Compiler）** 编译，游戏文本已编译进 `Cat Goes Fishing.exe` 中而非 `data.win`。此前社区基于替换 `data.win` 的旧版汉化补丁全部失效，需要降级到 2023 年万圣节 30 FPS 旧版。
>
> 本项目通过开源 `version.dll` 运行时渲染层 Hook + 本地字库生成重定向方案，**无需降级、保留 60 FPS、不修改原版 `Cat Goes Fishing.exe` 与 `data.win` 任何字节**，且**存档与图鉴/任务逻辑 100% 原版兼容**。

---

## 特性

- **适配最新 60 FPS 版**：兼容 Steam Build `15262279`（`Cat Goes Fishing.exe` SHA256: `394517449a62d87b1e1038f9f1501b39f3847c9201dfa03d1a83ec783b623f15`）。
- **零原文件修改**：原版 `Cat Goes Fishing.exe` 与 `data.win` 保持 100% 原始状态，卸载只需删掉 `version.dll` 与 `zhCN/` 文件夹。
- **零存档 / 图鉴 / 任务 Bug**：仅在 GameMaker 底层渲染与测宽函数（`GR_Text_*`）前实时翻译字符串，游戏内部对象名、存档 `meta.ini` / `sdata*.ini` 读写与图鉴/任务匹配均保持原版英文不变。
- **不影响 Steam 成就与联机统计**：经二进制检查，`EXTN` 扩展表中的 `Steamworks_x64.dll`、`steam_set_achievement`、`steam_set_stat`、`steam_upload_score` 等均保持原样，游戏本体无 VAC / 反作弊校验，`version.dll` 透明转发 `System32\version.dll` 全部 17 个导出函数。
- **高清中文字库 + 自动换行**：使用 Windows 自带 `System.Drawing`（默认微软雅黑，可自定义字体）在本地按需光栅化所需字形，并按 `draw_text_ext*` 目标宽度自动中文折行、避头尾标点。
- **动态模板翻译**：支持带数字、鱼名、进度的动态任务与 HUD 字符串（如 `Catch 2 Crayfin! [0/2]` → `捕获 2 条螯鳍鱼！[0/2]`）。
- **安全降级**：Hook 安装前严格校验 6 个目标函数入口特征码；若游戏未来更新导致偏移变化，自动跳过注入、直通原版英文，不崩溃。
- **纯开源、零版权资产**：仓库不包含任何游戏本体文件、`data.win` 或 `.exe`，补丁字库均由脚本从玩家自己的本地正版文件构建。

---

## 目录结构

```text
CatGoesFishing-zhCN/
├── loader/                  # Rust 零依赖 64 位 version.dll 代理加载器
│   ├── Cargo.toml
│   ├── build.rs
│   ├── version.def          # 导出全部 17 个 System32\version.dll 标准函数
│   └── src/lib.rs           # Proxy + CreateFileW 重定向 + 6 个 GR_Text_* Hook + 翻译与换行引擎
├── tools/
│   ├── render_font_atlas.ps1 # Windows GDI+ 高清中英文字体图集光栅化（支持自定义字体）
│   ├── patch_datawin.py      # 解码原 TXTR[1] 保留 EMBI 图标、末尾追加 PNG 与排序 FONT[0..9]
│   ├── merge_lang.py         # 合并 lang/parts/*.json 并校验占位符一致性
│   └── extract_strings.py    # 只读提取游戏候选文本，辅助补全覆盖率
├── lang/
│   ├── parts/                # 模块化中文词库（方便社区分文件 PR 校对）
│   │   ├── ui_and_items.json # UI、菜单、钓竿、鱼饵、船只、工具、升级、帽子、任务、提示、制作人员
│   │   ├── fish_names.json   # 全部 204 种鱼类名称
│   │   ├── fish_descs_a.json # 鱼类图鉴描述（前半）
│   │   └── fish_descs_b.json # 鱼类图鉴描述（后半）
│   └── zh-CN.json            # 合并后的完整简体中文语言包
├── install.ps1               # 一键构建并安装到 Steam 游戏目录
└── uninstall.ps1             # 一键安全卸载（还原纯英文原版）
```

---

## 安装方法

### 方式一：下载 Release（推荐，免装 Rust）
1. 前往本仓库 [Releases](https://github.com/sjtushaox3/CatGoesFishing-zhCN/releases) 下载 `CatGoesFishing-zhCN-v1.0.0.zip` 并解压（压缩包内含预编译 `version.dll`、词库与本地字库构建脚本，**不含任何游戏原文件**）。
2. 确保已安装 Python 3.10+（仅用标准库，无需 `pip install`）。
3. 在解压目录打开 PowerShell，运行：

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -GameDir "F:\SteamLibrary\steamapps\common\Cat Goes Fishing"
```

### 方式二：从源码构建

### 环境要求
- Windows 10/11 (x64)
- 正版 Steam《Cat Goes Fishing》（Build `15262279`）
- Python 3.10+（仅需标准库，无需 `pip install`）
- Rust `x86_64-pc-windows-gnu`（仅在需要从源码编译 `version.dll` 时需要；若使用 Release 预编译 `version.dll` 则无需安装 Rust）

### 一键安装

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -GameDir "F:\SteamLibrary\steamapps\common\Cat Goes Fishing"
```

可选项：
- `-FontFamily "Microsoft YaHei"`：指定本地任意已安装中文字体（例如 `"LXGW WenKai"`、`"Noto Sans SC"` 等）。
- `-DebugLog`：启用 `zhCN\debug.flag`，运行游戏后会在 `zhCN\loader.log` 与 `zhCN\untranslated.log` 记录日志和未命中英文词条，方便查漏补缺。

### 一键卸载

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -GameDir "F:\SteamLibrary\steamapps\common\Cat Goes Fishing"
```

卸载仅删除 `version.dll` 与 `zhCN\` 目录，游戏本体文件与存档完全不受影响。

---

## 技术原理简述

1. **DLL 代理**：利用 Windows 搜索顺序将 `version.dll` 放置在游戏根目录，懒加载并透明转发 `System32\version.dll` 全部 17 个导出函数。
2. **无损字体扩展**：在 `data.win` **副本**的文件末尾追加新的 `TXTR[1]` PNG（保留原左上角 `2048×2048` 区域内全部 14 个 `EMBI` 内嵌图标坐标不变）和按 Unicode 码点升序排列的 `FONT[0..9]`（适配 GameMaker `CFont::GetGlyph` 二分查找），仅原地修改 `FONT` 指针表、10 个字体 `TPAG` 条目与 `TXTR[1]` 表项，其余 chunk 零重定位。
3. **透明重定向**：IAT Hook `KERNEL32!CreateFileW`，将游戏打开 `data.win` 的请求重定向至 `zhCN\data.win`。
4. **渲染层拦截**：Hook GameMaker Runner 底层全部 6 个文本渲染与测量函数：
   - `GR_Text_Draw` (`0xA17940`)
   - `GR_Text_DrawColor` (`0xA17BB0`)
   - `GR_Text_DrawTransformed` (`0xA17E20`)
   - `GR_Text_DrawExtTransformedColor` (`0xA18210`)
   - `GR_Text_Height` (`0xA18640`)
   - `GR_Text_Width` (`0xA18810`)

   上述 6 个函数在 Build `15262279` 中均拥有相同的 15 字节无位置依赖序言，且 `split_lines`（`0xA18B60`）的全部调用点均来自这 6 个函数。

---

## 已知限制 & 路线图

- [ ] 游戏内少数**图片形式**的文字（如左侧竖排 `CATALOG` 按钮与背景 `SELL` 木牌）暂未替换为中文贴图（后续版本可通过替换对应 `TXTR`/`SPRT` 支持）。
- [ ] 可选：Hook `SetWindowTextW` 将窗口标题本地化为 `小猫钓鱼`。
- [ ] 欢迎贡献更多语言包（如繁体中文 `zh-TW.json`）与译文润色！

---

## 参与贡献

1. 编辑 `lang/parts/*.json` 中的译文（保持 `templates` 里的 `{}` 数量与英文键一致）。
2. 若想抓出游戏中漏翻的词条，在 `zhCN\` 目录下新建空文件 `debug.flag`，游玩后查看 `zhCN\untranslated.log`。
3. 运行 `python tools/merge_lang.py` 合并校验，并用 `install.ps1` 重新生成字库测试后提交 PR。

---

## 免责声明

- 本项目为非官方玩家开源项目，与《Cat Goes Fishing》开发商 Cat5Games 无任何隶属关系。
- 本仓库遵循 MIT 协议，**不包含任何游戏可执行文件、资源包或商业字体文件**；请支持正版游戏。
