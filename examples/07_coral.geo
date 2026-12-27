// geoFunc 示例：珊瑚 / 有机雕塑（平滑并集 + 环形分支 + 噪声表面）

let core = smoothUnion(
    sphere(0.95),
    sphere(0.68).move(0.95, 0.15, 0.35),
    0.55
);

// 一根斜向外伸的指状分支，围绕 Z 轴排 6 根；顶部再立一圈短芽和一根主芽
let branch = capsule(0.18, 1.00).rotY(56).move(1.18, 0, 0.42);
let buds = ring(6, capsule(0.13, 0.62).rotY(28).move(0.82, 0, 1.18));
let branches = ring(6, branch) | buds | capsule(0.17, 0.80).move(0, 0, 1.0);

let coral = smoothUnion(core, branches, 0.32);

// 噪声扰动：振幅 0.07、频率 2.3，让表面长出自然的凹凸
noise(0.07, 2.3, coral)