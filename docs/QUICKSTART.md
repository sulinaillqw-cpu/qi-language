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
