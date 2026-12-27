// geoFunc 示例：齿轮（二维轮廓 + 拉伸）
// 二维集合运算与三维完全一致：| 并、- 差、& 交，然后用 extrude 拉成三维。

let r_out = 2.0;                                // 齿根圆半径
let disc = circle(r_out);

// 单个轮齿：沿 +X 伸出的圆角矩形，再用 ring 绕 Z 轴均布 12 个
let tooth = roundRect(0.72, 0.56, 0.14).move(r_out + 0.06, 0);
let teeth = ring(12, tooth);

let hub_hole = circle(0.46);                    // 中心轴孔
let keyway = rect(0.16, 0.5).move(0.42, 0);     // 键槽
let lightening = ring(6, circle(0.24).move(1.15, 0)); // 6 个减重孔

let profile = (disc | teeth) - hub_hole - keyway - lightening;
extrude(profile, 0.8)