// geoFunc 示例：扭转塔（阵列开槽 + twist 扭麻花）

let tower = roundBox(1.7, 1.7, 4.4, 0.12);

// 沿高度方向阵列 5 条贯穿横槽 → 塔身变成镂空的框架
let slots = array(5, 0, 0, 0.86, roundBox(0.95, 2.4, 0.34, 0.10));
let holed = tower - slots;

// 每上升 1 个单位绕 Z 轴扭转 38°
twist(38, holed)