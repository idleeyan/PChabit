/* Trainer Hub data. The block between markers is strict JSON; hub.py reads it. */
window.TRAINERS = /*DATA*/[
  {
    "id": "xyjhl2",
    "game": "下一站江湖Ⅱ",
    "name": "江湖百晓生",
    "version": "v4.8.0",
    "group": "panel",
    "desc": "BepInEx 插件，F9 调出六页签面板（功能/装备/物品/属性/武功/经脉），并开 9527 网页面板，两侧共用同一份配置。",
    "hotkey": "F9",
    "note": "先从英文目录联接 E:\\Game\\NextJianghu2 启动游戏，进入存档后按 F9，或直接打开网页面板。",
    "panel": { "host": "127.0.0.1", "port": 9527, "label": "网页面板" },
    "launch": null,
    "opens": [
      { "label": "资料目录", "path": "下一站江湖2" },
      { "label": "武功图鉴", "path": "下一站江湖2/武功图鉴/武功图鉴.html" }
    ],
    "tags": ["bepinex", "harmony", "f9", "网页面板"]
  },
  {
    "id": "zongmen",
    "game": "宗门起源",
    "name": "点化神器",
    "version": "v5.6.2",
    "group": "panel",
    "desc": "浏览器修改器：物品/装备/武学一键发放到驿站，弟子永久属性、悟性点化、生产加速。",
    "hotkey": "",
    "note": "先启动游戏并进入存档，再运行启动脚本；脚本会起 8710 服务并自动打开浏览器。",
    "panel": { "host": "127.0.0.1", "port": 8710, "label": "网页面板" },
    "launch": { "label": "启动修改器", "path": "宗门起源/src/Start_ItemSpawner.bat" },
    "opens": [
      { "label": "使用说明", "path": "宗门起源/使用说明.md" },
      { "label": "资料目录", "path": "宗门起源" }
    ],
    "tags": ["lua", "网页", "物品发放", "属性修改"]
  },
  {
    "id": "tfsz",
    "game": "塔防山贼模拟器",
    "name": "寨务工坊",
    "version": "v1.17.8",
    "group": "program",
    "desc": "独立修改器：通过 CDP 附加运行中的游戏，11 个页签覆盖战斗/增益/装备/灵物/内丹/招募/角色/数值等。",
    "hotkey": "",
    "note": "先开游戏进入关卡，再启动修改器；按界面提示点击“附加”连接。",
    "panel": null,
    "launch": { "label": "启动修改器", "path": "塔防山贼模拟器/修改器/塔防山贼-寨务工坊.exe" },
    "opens": [
      { "label": "修改器目录", "path": "塔防山贼模拟器/修改器" },
      { "label": "英雄图鉴", "path": "塔防山贼模拟器/英雄图鉴网页/英雄图鉴.html" }
    ],
    "tags": ["cdp", "内存修改", "外置程序"]
  },
  {
    "id": "lod",
    "game": "守城英雄传",
    "name": "存档修改器 + 数值表 MOD",
    "version": "工程 v2",
    "group": "program",
    "desc": "图形版存档修改器（金币/钻石/物品/英雄等级星级/城堡等级/抽卡），另有解包打包数值表 MOD 工具。",
    "hotkey": "",
    "note": "双击启动图形修改器；改数值表请用 lod_tablemod.py，装回前会自动备份原版。",
    "panel": null,
    "launch": { "label": "启动存档修改器", "path": "守城英雄传/工具/启动修改器.bat" },
    "opens": [
      { "label": "工具目录", "path": "守城英雄传/工具" },
      { "label": "数据表（64 张）", "path": "守城英雄传/数据表" }
    ],
    "tags": ["存档修改", "数值表", "sqlite", "unity"]
  },
  {
    "id": "kr",
    "game": "王国重生",
    "name": "数值 MOD（Frida 注入）",
    "version": "产量×3 / 仓库×5",
    "group": "program",
    "desc": "无官方 API，通过 Frida 内存钩子修改建筑产量与仓库容量，卡片效率封顶 +1000%。",
    "hotkey": "",
    "note": "先启动游戏进入存档，再运行脚本；注入失败先看 mod 目录下的 inject_log.txt。",
    "panel": null,
    "launch": { "label": "启动 MOD", "path": "王国重生/mod/启动MOD.bat" },
    "opens": [
      { "label": "MOD 目录", "path": "王国重生/mod" },
      { "label": "使用说明", "path": "王国重生/mod/使用说明.md" }
    ],
    "tags": ["frida", "内存补丁", "逆向"]
  },
  {
    "id": "le",
    "game": "最后纪元",
    "name": "内置修改器 F3 + 存档编辑器",
    "version": "编辑器 V3.8.1",
    "group": "saveeditor",
    "desc": "游戏内 F3 修改器（Epoch_Hud）、1.5 存档编辑器（技能/词缀 ID 校准）、CT 表、离线修复补丁与战利品过滤器。",
    "hotkey": "F3",
    "note": "F3 修改器需按包内说明安装 MelonLoader；存档编辑器解压后直接运行。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "内置修改器 F3", "path": "最后纪元/最後紀元1.5工具_20261006/最後紀元內置修改器F3啟動" },
      { "label": "存档编辑器 V3.8.1", "path": "最后纪元/LastEpoch_1.5_editor_V3.8_补全技能资料" },
      { "label": "CT 修改表", "path": "最后纪元/Last Epoch_Public (v2.7.1) 中文汉化版.CT" },
      { "label": "战利品过滤器", "path": "最后纪元/超级战利品过滤器" }
    ],
    "tags": ["melonloader", "存档编辑器", "ct表", "过滤器"]
  },
  {
    "id": "vic3",
    "game": "维多利亚3",
    "name": "刀鱼作弊本地版 + 玩家加强",
    "version": "1.15 本地版",
    "group": "mod",
    "desc": "文件型作弊 MOD：刀鱼作弊 1.15 本地化版本，以及玩家加强整合包。",
    "hotkey": "",
    "note": "复制到 playset 并启用；注意与当前游戏版本匹配。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "刀鱼作弊 MOD", "path": "维多利亚3/MOD-刀鱼作弊-1.15本地版" },
      { "label": "玩家加强包", "path": "维多利亚3/玩家加强.rar" },
      { "label": "项目说明", "path": "维多利亚3/项目说明.md" }
    ],
    "tags": ["paradox", "作弊mod", "文件型"]
  },
  {
    "id": "ck3",
    "game": "十字军之王",
    "name": "神裔血脉 + 角色与领地工具箱",
    "version": "v2.40.0",
    "group": "mod",
    "desc": "神裔血脉：初代百级神性、四代递减、血脉返祖决议与贸易加成；另附 Character & Realm Toolkit 1.3.3。",
    "hotkey": "",
    "note": "解压到 CK3 的 mod 目录，在启动器 playset 中启用。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "神裔血脉 v2.40", "path": "十字军之王/神裔血脉MOD_v2.40.zip" },
      { "label": "工具箱 1.3.3", "path": "十字军之王/3808935867_Character___Realm_Toolkit_____1.3.3.zip" },
      { "label": "MOD 说明", "path": "十字军之王/神裔血脉MOD说明.md" }
    ],
    "tags": ["paradox", "血脉mod", "文件型"]
  },
  {
    "id": "kh2",
    "game": "骑马与砍杀2",
    "name": "FireControl + qkzwz",
    "version": "3.5.1 / 1.5.8",
    "group": "mod",
    "desc": "FireControl 火控 MOD（含 SubModule.xml 与 DLL）与 qkzwz 1.5.8 安装包。",
    "hotkey": "",
    "note": "MOD 解压到游戏 Modules；qkzwz 安装器按向导执行。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "FireControl", "path": "骑马与砍杀2/FireControl" },
      { "label": "qkzwz 安装器", "path": "骑马与砍杀2/qkzwzSetup/qkzwzSetup1.5.8.exe" },
      { "label": "MOD 资源记录", "path": "骑马与砍杀2/MOD资源记录.md" }
    ],
    "tags": ["bannerlord", "dll", "安装器"]
  },
  {
    "id": "longyin",
    "game": "龙胤立志传",
    "name": "自创武学 MOD",
    "version": "v2.4.2",
    "group": "mod",
    "desc": "LongYinCustomKungfuSkill 自创武学 MOD，附全量武学/天赋/属性 ID 对照表与数据导出。",
    "hotkey": "",
    "note": "按包内说明解压到游戏根目录或 MelonLoader Mods。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "MOD 包", "path": "龙胤立志传/LongYinCustomKungfuSkill-v2.4.2.zip" },
      { "label": "MOD 资源记录", "path": "龙胤立志传/MOD资源记录.md" },
      { "label": "属性 ID 对照", "path": "龙胤立志传/属性ID.md" }
    ],
    "tags": ["melonloader", "武学", "天赋"]
  },
  {
    "id": "sgz",
    "game": "英雄立志传三国志",
    "name": "六一居士 V12.9 等整合",
    "version": "V12.9",
    "group": "mod",
    "desc": "六一居士 MOD、天命人·武魂强化版、三山五岳传送符、实验性修改 MOD。",
    "hotkey": "",
    "note": "压缩包按各包内说明解压覆盖；覆盖前先备份原文件。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "六一居士 V12.9", "path": "英雄立志传三国志/六一居士MOD【V12.9】.rar" },
      { "label": "天命人·武魂强化", "path": "英雄立志传三国志/天命人·武魂强化版.rar" },
      { "label": "全部 MOD", "path": "英雄立志传三国志" }
    ],
    "tags": ["三国", "压缩包", "覆盖型"]
  },
  {
    "id": "gjfml",
    "game": "挂机伏魔录",
    "name": "上限破解 limit-breaker",
    "version": "游戏 v1.2.5",
    "group": "mod",
    "desc": "asar 注入型 MOD：33 处精确替换，解除等级/武学/功法/强化/倍速/扫荡/凝练/天赋等上限，不新增 UI、不改存档格式。",
    "hotkey": "",
    "note": "已实装到 app.asar（原文件备份为 app.asar.orig）；游戏更新后运行 node tools/deploy_mod.js limit-breaker --apply 重装。",
    "panel": null,
    "launch": null,
    "opens": [
      { "label": "改动清单", "path": "挂机伏魔录/mods/limit-breaker/README.md" },
      { "label": "MOD 工程说明", "path": "挂机伏魔录/README.md" },
      { "label": "存档结构与上限", "path": "挂机伏魔录/docs/存档结构与上限.md" },
      { "label": "部署工具", "path": "挂机伏魔录/tools" }
    ],
    "tags": ["asar", "上限破解", "electron", "挂机"]
  }
]/*END*/;
