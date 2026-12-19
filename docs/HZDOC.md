# 在 Qi 里读中文文档和查询词义

以下命令在解压后的 Windows x64 目录运行。源码仓库中把 `$qi` 改成 `./native_bootstrap/out/qi-native.exe`。将金语言联调包解压到 `handoff` 后即可照着试。

## 一、读写同一份正文

```powershell
$qi = './bin/qi.exe'
$d = './handoff/examples/hzdoc'
& $qi hzdoc encode ./examples/中文购物.qi ./购物.hzdoc --soa
& $qi hzdoc info ./购物.hzdoc
& $qi run ./购物.hzdoc
& $qi hzdoc decode ./购物.hzdoc ./还原.qi
& $qi hzdoc batch "$d/scene.txt" "$d/scene-bad-crc.hzdoc" "$d/scene-soa.hzdoc"
```

省去 `--soa` 即生成普通 HZDC1。解码不指定输出文件时将正文原样写入标准输出。普通 UTF-8 的 BOM、换行及扩展字符按原始字节保留。每个文件最多 32 MiB，解码正文也限 32 MiB，另有更小的编译器或合成器输入限制。输入文件名为 `.hzdoc` 时强制校验文档。其他扩展名按照文件头或 UTF-8 处理。

批次一行一个 JSON 对象，`index` 从 0 开始。只向合成器交付 `ok=true` 的 `text`。格式、长度、偏移、CRC 或可选 SHA-256 校验失败时该项返回 65，文件读不到时返回 66。全部成功进程返回 0，有失败返回 1，后续文件继续处理。使用独立的合成输出路径，不能把上轮输出当成本次结果。

## 二、从键盘输入拼音或五笔

```powershell
& $qi hzdoc ime yínháng
& $qi hzdoc ime yu3 8
& $qi hzdoc ime wubi tf
$doc = "$d/scene.hzdoc"
$idx = "$d/scene.context.json"
& $qi hzdoc find $doc yin2hang2
& $qi hzdoc find $doc wubi fghy
& $qi hzdoc query $doc $idx yu3
& $qi hzdoc query $doc $idx yu3 weather
& $qi hzdoc query $doc $idx text 行
& $qi hzdoc query $doc $idx wubi tfhh finance
& $qi hzdoc query $doc $idx text 行 --sense 银行中的行
& $qi hzdoc query $doc $idx 'lü4 deng1'
```

`ime` 可在打开文档前从本地字库选择拼音候选或查单字五笔编码，默认返回最多 16 项，可指定 1 到 64。`find` 通过本地五态字库在正文中找候选，不需要索引。`query` 按索引中的词、读音、应用场景和词义筛选。三个命令的字母输入都默认用拼音，也可显式写 `pinyin`。不标声调时忽略声调，可以直接用标调拼音，也可以用 1 至 5 标完整读音。`lv4`、`lü4`、`lu:4` 等价。五笔加 `wubi`，要精确查原文就用 `query` 的 `text` 模式。这里的键盘入口是文档查询命令，系统输入法不受影响。

`yu3` 对应“雨”和“语”，加 `weather` 才能确定是“雨”。第 13 个位置的“行”读 xing2，第 18 个位置的“行”读 hang2。不同词义可能共用一个位置，程序应保留未消歧的候选。

联调包里几组五笔编码与五态库 V55 的简码不同。索引记录“行”的 TFHH、“语”的 YGKG 和“水”的 IIII，字库在这三个字上分别存 TF、YGK 和 II。查具体场景时用 `query`，查本机字库时用 `ime` 或 `find`。不会自动将两套编码混为同一个候选。

## 三、核对语义和证据

`hzdoc.context/1` 是独立 UTF-8 JSON 文件，限 1 MiB。根对象含 `schema`、解码正文的 `text_sha256` 和按 `start` 排序的 `bindings`。从 0 开始按 Unicode 标量计数，变体选择符单独计数。每条含 `text`、`start`、`pinyin`、`app`、`sense`，可补充 `wubi`、`phenomenon` 和 `source`。图片必须同时给出 `image` 和 `image_sha256`。

```powershell
& $qi hzdoc query $doc $idx text 渲染图 --image ./handoff/release-oss/assets/studio_v2_mc_64spp_1080p.png
```

仅显式传入本地图片，且命中唯一候选、图片 SHA-256 一致时，`image_verified` 才为真。工具不会根据索引里的路径打开本地或网络资源。图片内容与摘要一致，仍不能证明是现场照片。

Qi 识别可选的来源标签 `kind`。渲染示例标为 `render`，教学说明为 `teaching`。声明观测须写 `observation` 并填写来源，建议另附采集时间、条件、单位和记录者。来源中有“渲染”或“教学”时优先按相应示例处理。其余标为 `unverified`。所有语义候选均为 `can_execute=false`。查询不会执行文档内容，也没有连接设备的接口。只有主动调用 `run` 才会把受信任的 Qi 源码作为程序运行。

## 四、按本机资源回放

```powershell
& $qi cpu-info
& $qi replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl --jobs auto --json
```

`logical` 为系统活动逻辑处理器总数，`available` 为结合进程亲和性得到的估计，`groups` 为处理器组数。Windows 负责线程放置。未指定 `--jobs` 时使用自动模式。按每 32 KiB 一份工作量估算，上限还受处理器和内存预算影响，最少一个线程。可用 `--jobs 4` 等正整数指定请求值。结果中的 `jobs` 是实际选择的线程数。目录测试再按待测文件数分配。当前验证目标为 Windows x64，跨组、容器配额与多路服务器的实际吞吐需要对应硬件验证。

`rps` 是执行阶段吞吐。端到端测量应从启动命令前计时，到进程返回后停止，包含打开文件、载入程序和线程启动。
