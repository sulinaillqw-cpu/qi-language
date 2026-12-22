# 用中文写第一个 Qi 程序

将以下内容保存为 UTF-8 文件 `购物.qi`。不需要写函数头、括号和花括号。

```qi
单价35，数量3。
商品总价是单价乘上数量，运费8。
如果商品总价达到100，运费改为0。
应付金额为商品总价加上运费。
输出应付金额。
```

从 Windows x64 解压包运行 `./bin/qi.exe run 购物.qi`。输出为 `105`。把数量改成 2，输出变成 `78`，其中包括 8 元运费。源码版使用 `./native_bootstrap/out/qi-native.exe`。仓库示例 `examples/中文购物.qi` 还会解释是否免运费。

## 如何表达意思

| 想做的事 | 可直接写的句子 |
|---|---|
| 取一个名字 | 数量3。数量为3。数量是3。把数量设成3。让数量等于3。任选一种。 |
| 改变已有值 | 数量改为数量加上1。 |
| 用文字表达结果 | 输出“今天，免运费。” |
| 多个条件 | 如果数量至少2并且数量不超过5，就显示“符合条件”，否则显示“不符合条件”。 |
| 确认计算结果 | 确认数量大于0。 |
| 分清边界 | “超过100”不含100，“达到100”“不少于100”“不低于100”都含100。 |

可以用句号、分号、换行或逗号分隔语句。条件与动作之间可以用逗号或“就”。例如“如果温度超过30，显示‘需要降温’，否则显示‘正常’。”变量名要先声明，多个名字有共同前缀时优先匹配更长的名字。文字用中文弯引号或英文双引号包围，里面的“否则”、逗号和句号仍是文字。数值用阿拉伯数字，单位写在变量名或输出文字里。乘除先于加减。布尔值可用“真”“假”，逻辑运算可用“并且”“或者”。

给数字、加引号的文字或布尔值取名时可以省去“为”。如名称本身含数字，使用“传感器2为25”明确边界。引用已有名称时可以写“班级人数40，缺勤人数2，出勤人数是班级人数减去缺勤人数，显示出勤人数。”同一作用域重复声明会报错，条件内只能更改已声明的值。

中文整句适合顺序计算、条件选择和断言。遇到“价格差不多”“尽量快”等缺少标准的描述会报错。当前不接受任意自由对话，也不在整句中混入函数声明、嵌套引号或反斜线。复杂模块继续使用完整 Qi 语法。

```qi
公开 函数 计算运费(总价: 整数) -> 整数 {
    如果 总价 >= 100 { 返回 0 }
    返回 8
}

公开 函数 主函数() {
    断言(计算运费(99) == 8)
    断言(计算运费(100) == 0)
}
```

中文整句直接生成编译器词元，和函数语法共用类型检查与字节码生成。也能把源码保存为 `.hzdoc`。文件读写、按场景消歧、图片核验和自动并发参见[文档和回放指南](HZDOC.md)。

## 编译和验证

```powershell
./bin/qi.exe check --json 购物.qi
./bin/qi.exe build 购物.qi -o 购物.lybc
./bin/qi.exe run-artifact 购物.lybc
./bin/qi.exe replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl --jobs auto --json
```

`QI4102` 表示类型不匹配，`QI4801` 表示条件矛盾/空区间，`QI4802` 表示规则死分支或自然中文句式未确定，`QI4803` 表示不变量越界。测试使用 `断言` 标记失败，`主函数` 的普通整数返回值不作为进程退出码。自动化调用请检查退出码。

## 进阶自然中文与 AI 自修复闭环（Phase 3a–3g）

除简单顺序句外，自然中文模式现已支持清单、映射、循环、记录、点号路径规则、库引用、枚举、`匹配`/`情况`/`默认`、`整数结果`/`可选整数` 与括号/一元表达式（完整示例见 `examples/中文*.qi`）：

```qi
枚举 状态：待审，已批，已拒 结束
记录 申请：编号: 整数，金额: 整数 结束
规则 审批风险：
    当 申请.金额 >= 1000 则 2
    默认 则 0
结束
```

推荐的人 + AI 协作命令：

```powershell
./native_bootstrap/out/qi-native.exe check --json app.qi                 # 结构化 code/line/column/fix_hint
./native_bootstrap/out/qi-native.exe explain QI4803                        # 诊断说明
./native_bootstrap/out/qi-native.exe policy-report app.qi --json --strict  # 死分支/重叠/不变量审计
./native_bootstrap/out/qi-native.exe fmt --to-qi app.qi -o app_std.qi      # 自然中文 -> 标准 Qi
./native_bootstrap/out/qi-native.exe spec --ai --json                      # 机器可读全量规格卡
./native_bootstrap/out/qi-native.exe run-artifact app.lybc --args 4,-2,0,7 # 多参直跑单测
```

<details>
<summary>v1.9 历史指令，仅适用于旧版 Rust 工程</summary>

# Qi（鳍）3 分钟零环境上手指南（v1.9.0，无需安装 Rust）

**Qi（鳍 / 奇语言）** 是一门面向软件开发者与 AI Agent 的**强确定性、零 `unsafe`、资源有界规则与受控应用编程语言**（`.qi` → Ed25519 签名 `.lybc` / 原生 `.qiaot`）：默认 `.qi-cache` 毫秒级冷启、纳秒级无箱 Frame JIT、指令/超时硬熔断、Shadow 影子双跑对比与零句柄泄漏。

---

## 方式一：全新电脑一键安装或直接运行 `qi`（零环境依赖，最快体验）

**一键安装（自动下载最新 Release 并强制校验 `SHA256SUMS.txt`）：**

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
```

```bash
# Linux x64 / macOS arm64
curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
```

也可前往 [GitHub Releases（Latest）](https://github.com/sulinaillqw-cpu/qi-language/releases/latest) 手动下载对应系统的预编译压缩包并解压：
- **Windows x64**：`qi-enterprise-<version>-windows-x64.zip`（静态 CRT，无需 Rust、无需 VC++ 运行库）
- **Linux x64**：`qi-enterprise-<version>-linux-x64.tar.gz`（`musl` 全静态主程序，无需匹配宿主机 glibc 版本）
- **macOS arm64**：`qi-enterprise-<version>-macos-arm64.tar.gz`（仅依赖系统库）

无需 `qi.toml` 工程配置，解压后即可运行：

```bash
# 1. 5 秒命令行即时求值 & 交互式终端 REPL
./bin/qi eval "[10, 20, 30][1] + 22"               # -> 42
./bin/qi eval 'f"7 % 3 = {7 % 3}"'                 # -> 7 % 3 = 1
./bin/qi repl                                      # 进入交互式会话（自动挂载 qi_std）

# 2. 直接运行单文件 .qi 规则，或输出函数级指令热点剖析
./bin/qi run policies/packs/sql_readonly.qi
./bin/qi run policies/packs/sql_readonly.qi --profile

# 3. 启动零依赖本地交互式 Web Playground（内置 Shadow 双跑 Diff 与热点可视化，http://127.0.0.1:8788）
./bin/qi playground

# 4. 离线回放、一站式安全审计与确定性基准测试（26 条官方 AI 安全护栏用例）
./bin/qi audit  policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl
./bin/qi replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl
./bin/qi bench  --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl --iterations 20

# 5. 默认开启内容寻址 SHA-256 .qi-cache（--no-cache 可关闭）；高频编辑/CI 可按需启用 5 分钟自动退出的本地 daemon
./bin/qi daemon start               # 默认关闭，按需开启，300s 无请求自动退出
./bin/qi --daemon run policies/ai_agent_security_pack.qi
./bin/qi daemon stop
```

### 编译签名卡带与启动多租户规则控制面（`qi hub`）

```bash
# 生成 Ed25519 密钥对（生产环境推荐下方的 keys.json 根信任轮换方案）
./bin/qi cartridge keygen --private priv.hex --public pub.hex

# 将策略源码编译并签名为便携 .lybc 规则卡带
./bin/qi cartridge sign \
  --source policies/ai_agent_security_pack.qi \
  --tenant prod-agent \
  --version ai-pack-v1.0 \
  --sign-key priv.hex \
  --out ai_pack.envelope.json

# 启动零 unsafe 多租户规则控制面与 Web 运维台（http://127.0.0.1:8787/，指标 /metrics）
./bin/qi hub serve --public-key pub.hex --dir ./hub-data --bind 127.0.0.1:8787
```

生产环境根信任密钥轮换与防回滚：

```bash
./bin/qi deps publisher init --dir ./publisher --source https://rules.example.com
./bin/qi deps publisher export --dir ./publisher --out ./keys.json
./bin/qi cartridge sign --publisher ./publisher --source policies/ai_agent_security_pack.qi --tenant prod-agent --version v1 --out ai_pack.envelope.json
./bin/qi hub serve --trust-root ./publisher/root.pub --keys ./keys.json --source https://rules.example.com --admin-token "$QI_HUB_ADMIN_TOKEN" --bind 0.0.0.0:8787
```

---

## 方式二：Python 宿主免 Rust 安装预编译 Wheel

从 [GitHub Releases](https://github.com/sulinaillqw-cpu/qi-language/releases/latest) 下载对应平台的 `qi_runtime-1.9.0-py3-none-<platform>.whl`：

```bash
pip install qi_runtime-1.9.0-py3-none-win_amd64.whl   # 或 manylinux2014_x86_64 / macosx_13_0_arm64
```

15 行 Python 即可启用限额保护与 Shadow 影子双跑：

```python
from qi_runtime import QiRuntime

with QiRuntime() as rt, rt.registry() as reg:
    reg.deploy("acme", "v1", "fun discount(price: Int) -> Int { return price * 90 / 100 }\nfun main() {}")
    reg.deploy_shadow("acme", "v2-candidate", "fun discount(price: Int) -> Int { return price * 85 / 100 }\nfun main() {}")

    res = reg.invoke("acme", "discount", [1000], timeout_ms=50, max_instructions=50_000)
    print("Active v1 result:", res["value"])          # 900（生产生效值）
    print("Shadow v2 diff:", res["shadow"])           # matched=False, shadow_value=850

    reg.promote_shadow("acme")                        # 原子切流（自动保留 v1 供一键回滚）
    print("Promoted v2 result:", reg.invoke("acme", "discount", [1000])["value"])  # 850
```

---

## 方式三：60 秒为 Claude Desktop / Cursor MCP 工具套上安全护栏

下载对应平台的 `qi-lang-runtime-1.9.0-<target>.tgz`（内置预编译 N-API 原生模块与 `qi-mcp-guardrail` 命令）：

```bash
npm install -g ./qi-lang-runtime-1.9.0-windows-x64.tgz   # 或 linux-x64 / macos-arm64
```

在 Claude Desktop（`claude_desktop_config.json`）或 Cursor（`.cursor/mcp.json`）中包裹任意下游 Stdio MCP 服务：

```json
{
  "mcpServers": {
    "erp-guarded": {
      "command": "qi-mcp-guardrail",
      "args": [
        "--envelope", "/path/to/ai_pack.envelope.json",
        "--public-key", "/path/to/pub.hex",
        "--watch",
        "--auto-rollback-failures", "2",
        "--audit-jsonl", "/path/to/mcp_audit.jsonl",
        "--",
        "npx", "-y", "@modelcontextprotocol/server-postgres", "postgresql://..."
      ]
    }
  }
}
```

每次 `tools/call`（含 JSON-RPC 2.0 批量数组）都会先进入 Qi（鳍）沙箱执行 fail-closed 审查，命中高危规则时直接拦截返回结构化 MCP 错误，绝不触达下游工具。

---

## 更多参考
- 官方模块化策略包：[`policies/README.md`](../policies/README.md)
- 标准库 `qi_std`（含 `json`/`pattern`/`decimal`/`net`/`datetime`/`list`）：[`libraries/qi_std/README.md`](../libraries/qi_std/README.md)
- AI 框架集成（Cursor / Claude Desktop / OpenAI / Anthropic / LangGraph）：[`examples/integrations/README.md`](../examples/integrations/README.md)
- Streamable HTTP / SSE MCP 网关：[`examples/mcp_guardrail_proxy/mcp_http_gateway.mjs`](../examples/mcp_guardrail_proxy/mcp_http_gateway.mjs)
- Go 多租户高并发 HTTP 网关：[`examples/go_crm_cmdb_gateway/main.go`](../examples/go_crm_cmdb_gateway/main.go)

</details>
