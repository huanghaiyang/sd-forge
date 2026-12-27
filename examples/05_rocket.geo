// geoFunc 示例：火箭（组合建模）
// 箭体、头锥、尾翼、舷窗、喷口全部用基础图元 + 集合运算拼装。

// 箭体 + 头锥（平滑并合）
let body = cylinder(0.62, 2.6).move(0, 0, 0.3);     // z: -1.0 .. 1.6
let nose = cone(0.62, 0.0, 1.3).move(0, 0, 2.25);   // 底面 z=1.6，尖端 z=2.9
let hull = smoothUnion(body, nose, 0.10);

// 两条装饰环槽
let groove1 = torus(0.63, 0.045).move(0, 0, 0.55);
let groove2 = torus(0.63, 0.045).move(0, 0, -0.35);
let hull2 = hull - groove1 - groove2;

// 舷窗：球面凹坑 + 圆环窗框（面向 -Y）
let window_dent = sphere(0.30).move(0, -0.62, 0.95);
let window_rim = torus(0.31, 0.07).rotX(90).move(0, -0.60, 0.95);
let hull3 = (hull2 - window_dent) | window_rim;

// 尾翼：二维轮廓（x 径向、y 高度）拉伸成薄片，立起来后环形排布 3 片
let fin2d = poly([[0.35, -0.85], [1.25, -1.08], [1.25, -0.45], [0.35, 0.65]]);
let fin = extrude(fin2d, 0.16).rotX(90);
let fins = ring(3, fin);

// 喷口：实心圆台掏空成喇叭口
let nozzle_solid = cone(0.52, 0.36, 0.62).move(0, 0, -1.12);
let nozzle_inner = cone(0.42, 0.24, 0.80).move(0, 0, -1.18);
let nozzle = nozzle_solid - nozzle_inner;

smoothUnion(smoothUnion(hull3, fins, 0.06), nozzle, 0.05)