//! 内置示例模型库（源码位于 `examples/*.geo`，通过 `include_str!` 编译进程序）。

pub struct Example {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub code: &'static str,
}

macro_rules! example {
    ($id:literal, $name:literal, $desc:literal, $file:literal) => {
        Example {
            id: $id,
            name: $name,
            description: $desc,
            code: include_str!(concat!("../examples/", $file)),
        }
    };
}

pub const EXAMPLES: &[Example] = &[
    example!(
        "hello",
        "入门 · 圆角方块打孔",
        "最基础的组合：圆角方块减去圆柱，再平滑并上一个圆环",
        "01_hello.geo"
    ),
    example!(
        "dice",
        "骰子 · 阵列挖孔",
        "圆角立方体上按 1~6 点阵挖出六个面的点数（镜面对称面之和为 7）",
        "02_dice.geo"
    ),
    example!(
        "gear",
        "齿轮 · 二维轮廓拉伸",
        "用二维集合运算绘制齿轮轮廓（圆 + 环形齿 - 减重孔），再拉伸成三维",
        "03_gear.geo"
    ),
    example!(
        "vase",
        "花瓶 · 旋转体",
        "二维轮廓平滑融合后挖空内腔，绕 Z 轴 revolve 成花瓶",
        "04_vase.geo"
    ),
    example!(
        "rocket",
        "火箭 · 组合建模",
        "圆柱箭体 + 圆锥头 + 平滑并合、旋转成型的尾翼、喷口与舷窗",
        "05_rocket.geo"
    ),
    example!(
        "mug",
        "马克杯 · 平滑并集",
        "圆柱掏空做杯身，倾斜圆环做把手，用 smoothUnion 融合把手根部",
        "06_mug.geo"
    ),
    example!(
        "coral",
        "珊瑚 · 噪声有机体",
        "球体熔接 + 环绕分支 + noise 表面起伏，做出有机珊瑚造型",
        "07_coral.geo"
    ),
    example!(
        "bracket",
        "机械法兰座 · 阵列与加强筋",
        "底板 + 轴套 + 四块加强筋平滑融合，阵列钻孔并掏出中心轴孔",
        "08_bracket.geo"
    ),
    example!(
        "tower",
        "扭转塔 · twist 扭麻花",
        "带螺旋开槽的方塔：先阵列挖出竖向槽，再用 twist 整体扭转",
        "09_twist_tower.geo"
    ),
];

pub fn default_example() -> &'static Example {
    &EXAMPLES[0]
}