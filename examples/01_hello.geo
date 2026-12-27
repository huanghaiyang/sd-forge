// geoFunc 入门：圆角方块打孔 + 顶面环槽 + 圆形底座
// block 方块 · bore 通孔 · groove 环槽
// 改数字自动重新生成，按 F5 立即生成。

let block = roundBox(2.8, 2.8, 1.6, 0.35);
let bore = cylinder(0.95, 4);
let groove = torus(1.15, 0.16).move(0, 0, 0.8);
let plate = cylinder(1.95, 0.28);

let body = block - bore - groove;
smoothUnion(body, plate.move(0, 0, -0.94), 0.22)