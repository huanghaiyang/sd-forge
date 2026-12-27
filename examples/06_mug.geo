// geoFunc 示例：马克杯（圆柱掏空 + 圆环把手 + 平滑并集）

let outer = cylinder(1.0, 2.3);                       // 杯身外壁，z: -1.15 .. 1.15
let cavity = cylinder(0.85, 3.0).move(0, 0, 0.62);    // 内腔：底面 -0.88，顶部超出杯口
let handle = torus(0.62, 0.155).rotX(90).move(1.30, 0, 0.08); // 竖立的把手

// 把手与杯身平滑熔接，最后统一减去内腔（顺手切掉把手伸进杯内的部分）
smoothUnion(outer, handle, 0.12) - cavity