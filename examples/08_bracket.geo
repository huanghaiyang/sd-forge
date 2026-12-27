// geoFunc 示例：机械法兰座（平滑并集 + 环形加强筋 + 阵列钻孔）

let plate = roundBox(4.4, 4.4, 0.42, 0.14);   // 底板，z: -0.21 .. 0.21
let hub = cylinder(0.85, 1.5).move(0, 0, 0.65); // 中央轴套，z: -0.10 .. 1.40
let bore = cylinder(0.48, 4.0).move(0, 0, 0.8); // 中心轴孔

// 加强筋：XZ 平面内的三角形薄片，绕 Z 轴均布 4 块
let rib2d = poly([[0.45, 0.18], [1.95, 0.18], [0.55, 0.98]]);
let rib = extrude(rib2d, 0.20).rotX(90);
let ribs = ring(4, rib);

// 四个安装孔（2 × 2 阵列）
let bolts = grid(2, 2, 1, 3.3, 3.3, 0, cylinder(0.27, 2.0));

let body = smoothUnion(smoothUnion(plate, hub, 0.22), ribs, 0.12);
body - bolts - bore