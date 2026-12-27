// geoFunc 示例：旋转花瓶（二维轮廓 + revolve）
// 二维轮廓里 x 表示旋转半径、y 表示高度（旋转后成为 Z 轴）。

let foot = roundRect(1.7, 0.3, 0.12).move(0, 0.15); // 圈足
let belly = circle(1.05).move(0, 1.15);              // 瓶腹
let neck = roundRect(1.25, 1.6, 0.28).move(0, 2.0);  // 瓶颈
let lip = circle(0.62).move(0, 2.75);                // 瓶口

// 用平滑并集把四段轮廓熔成一条流畅的曲线
let solid = smoothUnion(
    smoothUnion(foot, belly, 0.30),
    smoothUnion(neck, lip, 0.35),
    0.40
);

// 向内收 0.15 得到闭口内腔，得到均匀壁厚的壳体；再从顶部开一个口
let shell = solid - offset(-0.15, solid);
let opening = rect(0.84, 1.8).move(0, 3.6);
let profile = shell - opening;

revolve(profile)