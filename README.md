# SDForge

> 基于几何语言 **geoFunc** 与 **Rust** 的 3D 模型生成软件 —— 用集合运算（并 / 交 / 差 / 异或）与函数式变换描述模型，实时生成网格并交互预览。

![SDForge 主界面](docs/screenshots/main.png)

SDForge 采用类 libfive 的 **SDF（带符号距离场）函数式建模** 路线：每个图元是一个距离函数，集合运算就是 `min / max`，平滑并集 / 差集 / 交集用多项式平滑过渡。源码经求值生成 SDF 树 → 编译为线性字节码 → 并行采样 → Surface Nets 提取封闭网格（同时保留原生四角面与三角化结果）→ 导出 STL / OBJ / GLB / 预览图。**全程纯 CPU**（Rust + rayon），不依赖显卡驱动或 OpenGL 计算；采样、网格提取与软件渲染均已多线程并行。

---

## 功能特性

- **geoFunc 语言**：`let` / `def` 变量与函数、`|` `^` `&` `+` `-` 集合运算符、`smoothUnion` 等多项式平滑、`extrude` / `revolve` 二维转三维、`array` / `grid` / `ring` 阵列、`twist` / `noise` / `shell` / `offset` 修形，共 **67 条内置条目**（含方法链写法）。
- **桌面 GUI（egui）**：语法高亮代码编辑器、后台线程生成（编辑后防抖自动重建，不卡界面）、纯 CPU 实时 3D 视口（左键旋转 / 右键或 Shift 平移 / 滚轮缩放 / 双击复位）、9 个内置示例、材质与着色模式切换、**三角面 / 四角面切换**、**10 档分辨率预设（32 ~ 384）+ 24 ~ 384 任意格数精确输入**、构建统计、语言速查窗口、中文错误诊断卡片。
- **命令行 `sdforge-cli`**：`build`（导出 STL / OBJ / GLB 并可渲染 PNG 预览，`--faces tri|quad` 切换面片类型）、`check`、`info`、`list`、`examples`。
- **三角面 / 四角面切换**：Surface Nets 原生四边形与三角化结果同时保留，切换即时生效——「实体+边线 / 线框」在四角面模式下只画每个四边形的 4 条边框（不画对角线），三角面模式则显示拆分对角线；OBJ 按当前面片类型导出（`f a b c` 或 `f a b c d`）；STL 与 GLB 规范只支持三角面，始终输出三角化结果。
- **导出**：二进制 STL（3D 打印 / 切片通用，Z-up，三角面）、OBJ（带法线，Z-up，可选三角面或四角面）、glTF 2.0 二进制 GLB（内嵌法线与当前材质颜色，已转换为 Y-up，可直接拖入 Blender / 3D 查看器 / three.js，三角面）、2× 超采样 PNG 预览图。
- **中文诊断**：错误信息带行号、列号、源码行与 `^^^` 指示，并对拼写错误的函数名 / 方法名 / 变量名给出修改建议（如 `spher` → 你是不是想写 `sphere`）。
- **零 GPU 计算依赖**：网格化（rayon 并行采样）与软件光栅渲染（透视相机、z-buffer、Blinn-Phong 三点布光、地面网格、线框、坐标轴方向标）全部为纯 Rust CPU 实现。
- **多线程 CPU 渲染**：整幅画面按水平行带切分，每带预先分桶只携带与它相交的三角形 / 边线，由 rayon 并行光栅化并直接降采样为 RGBA，结果与单线程逐像素一致；高光指数用平方求幂替代 `powf`。

| 示例 | 语言速查 | 错误诊断 |
| --- | --- | --- |
| ![示例](docs/screenshots/dice.png) | ![语言速查](docs/screenshots/docs.png) | ![错误诊断](docs/screenshots/error.png) |

控制面板底部「构建信息」（此处为滚动后的截图）：「网格与面片」区有 10 档分辨率预设、精确格数输入与三角面 / 四角面切换；导出区为 STL / OBJ / GLB 三按钮等宽排列；构建信息同时列出 **三角面** 与 **四角面** 两种面数。

![构建信息](docs/screenshots/stats.png)

![四角面线框（vase，线框模式）](docs/screenshots/quad.png)

![九个内置示例](docs/screenshots/examples.png)

---

## 快速开始

### 直接运行桌面版

```
D:\sgames\sdforge\target\release\sdforge.exe
```

也可以把 `.geo` 文件拖到窗口里，或用命令行参数打开：`sdforge.exe examples\05_rocket.geo`。

### 使用命令行工具

```powershell
# 导出二进制 STL + 渲染 1280×900 预览图
target\release\sdforge-cli.exe build examples\05_rocket.geo -o rocket.stl --res 160 --preview rocket.png

# 按输出扩展名还可导出 OBJ 或 glTF 2.0 二进制（.glb，内嵌 --material 选定的材质色）
target\release\sdforge-cli.exe build examples\01_hello.geo -o hello.glb --res 160 --material 0

# OBJ 按四角面导出（f a b c d，Surface Nets 原生四边形）；线框预览同样不画对角线
target\release\sdforge-cli.exe build examples\04_vase.geo -o vase_quads.obj --res 160 --faces quad

# 只做语法 / 类型检查，不网格化（很快）
target\release\sdforge-cli.exe check examples\02_dice.geo

# 构建并打印网格统计
target\release\sdforge-cli.exe info examples\03_gear.geo --res 192

# 列出全部内置函数与语法速查
target\release\sdforge-cli.exe list

# 把 9 个内置示例导出为 .geo 文件
target\release\sdforge-cli.exe examples my-examples
```

`build` 常用选项：`-o/--out <文件>`（输出扩展名决定格式：`.stl` 二进制 / `.obj` / `.glb`）、`--res <8..384>`（网格分辨率，默认 128）、`--faces tri|quad`（面片类型，默认 `tri`：`quad` 时 OBJ 输出四角面 `f a b c d`，线框预览不画对角线；STL / GLB 始终三角化并打印提示）、`--ascii`（文本 STL）、`--preview <png>`、`--width/--height`、`--material <0..4>`（0 陶土橙 / 1 钴蓝 / 2 青瓷 / 3 紫晶 / 4 银灰，同时写入 GLB 材质）、`--mode solid|wire|both`、`--pitch/--yaw`（相机俯仰 / 方位角，度）、`--no-grid`。以 `-` 开头的负数参数请写成 `--yaw=-56`。带 `--preview` 时会分别打印预览渲染耗时与 PNG 编码保存耗时。

### 从源码构建

需要 Rust 工具链（edition 2024，已在 rustc 1.99.1 验证）；项目已带 `.cargo/config.toml` 使用 rsproxy 稀疏镜像。

```powershell
cd D:\sgames\sdforge
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test              # 单元测试（核心库 + 语法高亮）
cargo build --release   # 产物：target\release\sdforge.exe 与 sdforge-cli.exe
```

---

## 界面导览

窗口从左到右分为三栏：

1. **控制面板（左）**
   - **示例模型**：3×3 示例切换；点击后立即载入并重新生成，再点一次可恢复示例原始代码。
   - **网格与面片**：分辨率滑条（24 ~ 384，最长边体素格数）、10 档快捷预设（32 / 48 / 64 / 96 / 128 / 160 / 192 / 256 / 320 / 384，两行五列）、「精确格数」输入框（可拖动或用键盘键入任意 24 ~ 384 的整数）；**面片类型** 三角面 / 四角面分段切换（只影响线框、统计与 OBJ 导出，不重新网格化，切换即时生效）；修改分辨率后自动重新生成。
   - **外观与着色**：5 种材质色块（陶土橙 / 钴蓝 / 青瓷 / 紫晶 / 银灰）、着色模式（实体 / 实体+边线 / 线框）、地面参考网格开关。
   - **视图**：等轴测（复位并居中）、前视、顶视、右视。
   - **导出**：导出 STL（三角面）、导出 OBJ（跟随当前面片类型：三角面 `f a b c` / 四角面 `f a b c d`）、导出 GLB（Y-up、内嵌当前材质颜色、三角面）、导出预览图 PNG（后台线程 2× 超采样渲染，线框同样跟随面片类型）。
   - **构建信息**：顶点 / 三角面 / 四角面 / 边线（四角面边框）数、表面积、体积、包围盒、分辨率、字节码指令数、求值 / 采样 / 提取耗时、视口渲染耗时（含并行线程数）。
2. **代码编辑器（中）**：语法高亮、行号、实时行 / 列显示；文件名旁的 `●` 表示有未保存修改；面板右边缘可拖动调宽。
   - 左侧「自动生成」勾选时，停止输入约 0.3 秒后后台自动重建；取消勾选后可手动按 **F5 / Ctrl+Enter** 或点「生成 F5」。
   - 「生成」采用后台线程 + 任务序号，只应用最新一次请求的结果，过期结果自动丢弃。
3. **3D 视口（右）**：显示网格渲染结果与浮层信息；出错时视口下方弹出红色诊断卡片。
   - **左键拖动**：轨道旋转；**右键 / 中键拖动** 或 **Shift+左键**：平移；**滚轮**：缩放；**双击**：复位取景。
   - 拖动 / 缩放时先用半分辨率草稿保证跟手，停手 160 ms 后自动补一张全分辨率画面。

**快捷键**：`F5` / `Ctrl+Enter` 立即生成 · `Ctrl+S` 保存 `.geo` · `Ctrl+O` 打开 `.geo` · 拖放 `.geo` 文件到窗口即可打开。

**状态徽标**（右上角）：`已就绪`（绿色）· `生成中…`（黄色）· `有错误`（红色）· `待生成`（蓝色，仅关闭自动生成时出现）。

---

## geoFunc 语言速览

```geofunc
// 最后一条顶层语句的值就是模型
let block = roundBox(2.8, 2.8, 1.6, 0.35);
let bore = cylinder(0.95, 4);
let groove = torus(1.15, 0.16).move(0, 0, 0.8);
let plate = cylinder(1.95, 0.28);

let body = block - bore - groove;
smoothUnion(body, plate.move(0, 0, -0.94), 0.22)
```

- **值类型**：数字、三维模型、二维轮廓、列表（仅 `poly` 参数用）、函数。数字之间 `+ - * / % **` 为算术；同类型图形之间 `|`（并，或 `+`）、`-`（差）、`&`（交）、`^`（异或）为集合运算。
- **优先级**（低 → 高）：`|` → `^` → `&` → `+ -` → `* / %` → 一元 `-` → `**`（右结合）→ 后缀：调用 / 方法 / 下标。
- **变量与函数**：`let x = 表达式;`、`def f(a, b) = 表达式;`（函数定义时捕获当前环境，允许覆盖内置函数名）；预置常量 `pi`、`tau`。最后一次 `let` / `def` 的值也会成为“最后一条语句的值”。
- **方法链**（`接收者.方法(...)`）：
  - 集合运算类把接收者放在参数最前：`.union(x)`、`.diff(x)`、`.intersect(x)`、`.xor(x)`、`.smoothUnion(x, k)`、`.smoothDiff(x, k)`、`.smoothIntersect(x, k)`、`.extrude(h)`、`.revolve()`。
  - 变换 / 修形类把接收者放在参数最后：`.move(x, y, z)`、`.rotX(deg)`、`.rotY(deg)`、`.rotZ(deg)`、`.scale(...)`、`.mirrorX()`、`.mirrorY()`、`.mirrorZ()`、`.offset(d)`、`.shell(t)`、`.twist(k)`、`.noise(amp, freq)`、`.ring(n)`、`.array(n, dx, dy, dz)`。
- **坐标约定**：默认 Z 轴向上；`cylinder(r, h)`、`cone(r1, r2, h)`、`capsule(r, h)` 沿 Z 轴居中；`extrude(profile, h)` 沿 Z 轴居中；`revolve(profile)` 中轮廓的 `x` 是旋转半径、`y` 是高度（旋转后成为 Z）；旋转角度为**角度制**，绕 Z 正向旋转符合右手定则（从 +Z 俯视为逆时针）。
- **二维轮廓**：`circle`、`rect`、`square`、`roundRect`、`poly([[x,y],...])`，可用 `| - & ^`、平滑运算、`move(x,y,p)`、`rotZ`、`scale`、`mirrorX/Y`、`offset`、`array(n,dx,dy,p)`、`ring(n,p)`，再经 `extrude` / `revolve` 变三维。
- **更多**：`union/diff/intersect/xor/smoothUnion/smoothDiff/smoothIntersect`、`array(n,dx,dy,dz,shape)`、`grid(nx,ny,nz,dx,dy,dz,shape)`、`ring(n,shape)`、`offset(d,shape)`、`shell(t,shape)`、`twist(deg_per_unit,shape)`、`noise(amp,freq,shape)`。

完整语法、全部 67 条内置函数 / 方法 / 运算符签名与示例见 **[docs/geoFunc语言参考.md](docs/geoFunc语言参考.md)**；软件内也可随时点右上角「语言速查」搜索查看。

---

## 内置示例

| 文件 | 名称 | 主要知识点 |
| --- | --- | --- |
| `01_hello.geo` | 入门 · 圆角方块打孔 | `roundBox - cylinder - torus`、`smoothUnion` |
| `02_dice.geo` | 骰子 · 阵列挖孔 | `grid(2,3,1)` 等六个面的点数阵列、`-` 与并集组合 |
| `03_gear.geo` | 齿轮 · 二维轮廓拉伸 | 二维 `|` `-`、`ring(12, roundRect)`、`extrude` |
| `04_vase.geo` | 花瓶 · 旋转体 | 二维 `smoothUnion`、`offset(-0.15, …)` 掏空、`revolve` |
| `05_rocket.geo` | 火箭 · 组合建模 | `cone`、`torus.rotX(90)` 舷窗、`poly` + `extrude` + `ring(3)` 尾翼 |
| `06_mug.geo` | 马克杯 · 平滑并集 | 圆柱挖空 + 倾斜圆环把手 + `smoothUnion` |
| `07_coral.geo` | 珊瑚 · 噪声有机体 | 球体熔接、`ring(6, capsule.rotY)` 分支、`noise` 表面起伏 |
| `08_bracket.geo` | 机械法兰座 · 阵列与加强筋 | `grid(2,2)` 钻孔、加强筋、中心轴孔 |
| `09_twist_tower.geo` | 扭转塔 · twist 扭麻花 | `array(5)` 竖槽 + `twist(38, …)` |

示例源码位于 `examples/`，并通过 `include_str!` 编译进 GUI 与 CLI。

---

## 技术架构

```
.geo 源码
   │  lexer / parser        词法、递归下降语法分析 → AST（Span 记录行列）
   ▼
  eval                      求值（变量 / 函数 / 内置函数 / 方法链 / 类型检查 / 拼写建议）→ SDF 树（Sdf / Sdf2）
   │
   ▼
 bytecode::compile          计算保守包围盒 → 编译为线性字节码（值栈 vals[512] + 点栈 pts[128]）
   │                         域变换 Enter*/Exit(ds) 成对配平；缩放用 Exit(ds) 乘补偿系数；零分配逐点求值
   ▼
 mesh::polygonize           PAD=3 的自适应网格上 rayon 并行采样 → 按 Z 层并行 Surface Nets 提取四边形（同时存 quads 与三角化 tris，edges 为四角面边框）
   │                         法线取 SDF 梯度的四点四面体差分（并行）；signed volume < 0 时自动翻转绕序
   ▼
 export / render            二进制·文本 STL、OBJ（三角面 / 四角面）、GLB；多线程软渲染 RGBA（行带并行 + 图元分桶，线框随 FaceMode 切换，GUI 视口与 PNG 导出共用）
```

| 模块 | 职责 |
| --- | --- |
| `src/lexer.rs` `src/ast.rs` `src/parser.rs` | 词法分析（含全角标点提示）、AST、递归下降解析 |
| `src/eval.rs` | 求值器、67 条内置函数 / 方法定义（`BUILTIN_DOCS` 与 `is_builtin` 共用同一份数据）、诊断与拼写建议 |
| `src/sdf.rs` | `Sdf` / `Sdf2` 树与保守包围盒计算 |
| `src/bytecode.rs` | 字节码编译与逐点求值（含 `smin`、多边形距离、`value_noise`、法线梯度） |
| `src/mesh.rs` | Surface Nets 网格化（采样、顶点放置与三方向四边形生成均按层并行，顺序确定）；同时保留原生四角面 `quads` 与三角化 `tris`（`quads[i]` 沿对角线拆成 `tris[2i]`、`tris[2i+1]`），`FaceMode` 与 `wire_edges` / `face_count`；网格统计（顶点 / 三角面 / 四角面 / 边线 / 面积 / 体积 / 包围盒） |
| `src/export.rs` | STL（二进制 / 文本，三角面）、OBJ（三角面 / 四角面）、glTF 2.0 二进制 GLB 导出；`export_with_faces` |
| `src/render.rs` | 多线程软件光栅渲染器：行带并行（每带独立画布与图元分桶）、透视相机、背面剔除、z-buffer、透视校正插值、Blinn-Phong 三点布光、地面网格、线框（三角面 / 四角面）、方向标、超采样 |
| `src/lib.rs` | 对外入口 `check` / `build` / `build_mesh`、`Diag::render`、`Timings` |
| `src/examples.rs` | 9 个内置示例元数据（`include_str!` 嵌入源码） |
| `src/main.rs` `src/ui/*` | egui 桌面端：主题 / 语法高亮 / 主界面（控制面板、编辑器、视口、速查窗口、导出、截图自检） |
| `src/bin/sdforge-cli.rs` | 命令行工具 `sdforge-cli` |
| `build.rs` `assets/` `scripts/gen_icon.py` | Windows 图标与版本资源嵌入；图标由 SDForge 自带渲染器渲染示例模型 + PIL 圆角裁切生成 |

**性能要点**

- 求值一次得到字节码，采样与网格提取都在字节码上逐点执行，无堆分配；采样按 Z 层并行，Surface Nets 的顶点放置与三方向四边形生成也按层由 rayon 并行（顶点 / 面片顺序与串行版本一致，可逐位复现）。
- 软件渲染按水平行带并行：每带拥有独立的小画布（行区间 `[y0, y1)`，带高约为总高 ÷ (4 × 线程数)，取超采样倍数的整数倍），并预先按屏幕行范围把三角形与边线分桶到各带；带内依次完成背景 → 网格 → 实体 → 边线 → 方向标并直接降采样为 RGBA。单元测试 `banded_render_matches_single_band_pixel_for_pixel` 保证与单带整幅渲染逐像素一致。
- 分辨率 `N` 指最长边的体素格数，采样点数约 `O(N³)`；分辨率上限：库 8..1024（并限制采样点 ≤ 3.6 亿），GUI 24..384（十档预设 + 精确输入），CLI 8..384。
- GUI 视口渲染按 `RenderSig`（网格版本 + 相机 + 材质 + 面片类型 + 模式 + 网格开关 + 画面尺寸）缓存；切换三角面 / 四角面不重新网格化，只重绘视口（Solid 模式不生成线框边，直接复用缓存）；拖动时半分辨率草稿，停手后全分辨率补帧；PNG 导出在后台线程以 2× 超采样渲染。
- 参考实测（16 线程 CPU）：`09_twist_tower.geo` 分辨率 192（265,300 三角面）网格总计约 185–260 ms（采样约 65–105 ms、提取约 50–140 ms）；1280×900 预览（2× 超采样，2560×1800 画布，实体 + 边线）渲染约 96–101 ms，PNG 编码保存约 20–25 ms；同一命令（`build … --res 192 --preview`）总耗时优化前为 845–1048 ms，优化后为 338–440 ms。`01_hello.geo` 分辨率 128 带预览总耗时约 210 ms（网格 118 ms、渲染 57 ms、编码 20 ms）。
- GLB 导出已用 Blender 5.2 LTS 无头导入校验（`01_hello.geo`、`04_vase.geo`）：对象名、顶点数、三角面数、包围盒（经 Y-up → Z-up 还原后与建模坐标一致）及材质底色均与导出数据相符。

---

## 项目结构

```
D:\sgames\sdforge
├─ Cargo.toml / build.rs / .cargo\config.toml
├─ assets\                 icon.ico（多尺寸）、icon_128.rgba（窗口图标）
├─ examples\               9 个 .geo 示例
├─ docs\                   语言参考、截图（screenshots\）
├─ scripts\gen_icon.py     重新生成图标
├─ src\
│  ├─ main.rs              GUI 入口
│  ├─ bin\sdforge-cli.rs   命令行工具
│  ├─ ui\                  app.rs / theme.rs / highlight.rs / mod.rs
│  └─ lexer / ast / parser / eval / sdf / bytecode / mesh / export / render / examples / lib
└─ target\release\         sdforge.exe、sdforge-cli.exe
```

---

## 开发与测试

```powershell
cargo test                                   # 全部单元测试
target\debug\sdforge-cli.exe examples out    # 把内置示例导出到 out 目录
python scripts\gen_icon.py                   # 先构建 sdforge-cli，再重新生成 assets/icon.ico 与 icon_128.rgba
```

开发自检环境变量（`sdforge.exe`）：

| 变量 | 作用 |
| --- | --- |
| `SDFORGE_SHOT=<png 路径>` | 等待首个模型渲染完成后截取整窗 PNG 并退出（界面回归自检） |
| `SDFORGE_EXAMPLE=<id>` | 启动时载入指定示例（`hello` `dice` `gear` `vase` `rocket` `mug` `coral` `bracket` `tower`） |
| `SDFORGE_RES=<24..384>` | 初始网格分辨率 |
| `SDFORGE_MATERIAL=<0..4>` / `SDFORGE_MODE=solid\|wire` / `SDFORGE_FACES=tri\|quad` / `SDFORGE_GRID=0` | 初始材质 / 着色模式 / 面片类型 / 关闭地面网格 |
| `SDFORGE_DOCS=1`（可选 `SDFORGE_DOCS_Q=<关键词>`） | 启动时打开语言速查窗口 |
| `SDFORGE_SIDE_SCROLL=<像素偏移>` | 仅与 `SDFORGE_SHOT` 同用：把左侧控制面板滚到指定偏移（如 `600` 可截到「构建信息」） |

---

## 已知限制

- SDF 网格化基于规则体素网格：分辨率不足时细小特征（薄壁、窄槽）会丢失或出现阶梯感，此时请提高分辨率或放大特征尺寸。
- 渲染器为纯 CPU 光栅化（按行带多线程并行）；性能随 CPU 线程数提升，单核环境会退化为串行。
- 坐标约定：SDF 建模、STL / OBJ 与界面均为 Z 轴向上；GLB 导出遵循 glTF 2.0 规范转换为 Y 轴向上（`(x, y, z) → (x, z, −y)`，纯旋转，不改变绕序）。
- `ellipsoid` 使用近似距离场；`noise` 扰动后不再满足严格 Lipschitz 条件，极端参数下低分辨率可能出现表面破损，可提高分辨率或减小振幅。
- 二维轮廓只支持 `extrude` / `revolve` 两种升维方式；`poly` 要求顶点按顺序给出且面积非 0。
- 导出 STL / GLB 不做外部水密性修复，只保证 SDF 网格化本身的封闭性（Surface Nets 在实体闭合时输出封闭网格）。
- 面片类型：四角面是 Surface Nets 的原生拓扑，仅用于四角面线框显示与 OBJ 导出；STL 与 glTF 2.0 规范只支持三角面，导出时自动三角化。四角面网格在少数鞍点体素面（棋盘型歧义面）处会出现 4 个四边形共边，三角化后不影响封闭性（三角形水密性由现有测试保证）。
- 界面为简体中文；Windows 下通过 `build.rs` + winresource 嵌入图标（需要 Windows SDK 的 `rc.exe`，当前环境已验证可用）。