// geoFunc 示例：骰子（相对两面的点数之和为 7）
// 演示 grid / 并集 / 差集：用「圆角立方体 - 各面点坑」得到骰子。

let body = roundBox(2.2, 2.2, 2.2, 0.3);
let pip = sphere(0.36);   // 点数凹坑
let p = 0.58;              // 同面点距
let h = 1.1;               // 立方体半边长（表面位置）

let top = pip.move(0, 0, h);                         // +Z：1 点
let bottom = grid(2, 3, 1, p, p, 0, pip).move(0, 0, -h); // -Z：6 点
let front = pip.move(-p, -h, p) | pip.move(p, -h, -p);   // -Y：2 点（对角）
let back = (grid(2, 2, 1, p, p, 0, pip) | pip).move(0, h, 0); // +Y：5 点
let right = pip.move(h, -p, p) | pip.move(h, 0, 0) | pip.move(h, p, -p); // +X：3 点
let left = grid(1, 2, 2, 0, p, p, pip).move(-h, 0, 0);   // -X：4 点

body - (top | bottom | front | back | right | left)