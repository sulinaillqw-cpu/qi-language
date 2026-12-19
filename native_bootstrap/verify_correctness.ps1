#Requires -Version 7.0
param([string]$Bin = "$PSScriptRoot/out", [switch]$TypesOnly)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$q = (Resolve-Path "$Bin/qi-native.exe").Path
$dir = Join-Path ([IO.Path]::GetTempPath()) ("qi-correctness-" + [guid]::NewGuid())
[IO.Directory]::CreateDirectory($dir) | Out-Null
$count = 0
function Assert-QiCommand([bool]$Success, [string]$Pattern, [string[]]$Command) {
    $msg = & $q @Command 2>&1 | Out-String
    if (($LASTEXITCODE -eq 0) -ne $Success -or $msg -notmatch $Pattern) {
        throw "qi $Command returned $LASTEXITCODE $msg"
    }
    $script:count++
    return $msg.Trim()
}
try {
    $file = "$dir/sample.qi"
    $bc = "$dir/sample.lybc"
    foreach ($bad in @(
        'pub fun score() -> Int { return "hello" } pub fun main() { print(score()+1) }',
        '公开 函数 计算() -> 整数 { 返回 "文本" } 公开 函数 主函数() { 打印(计算()) }',
        'pub fun main() { let x: Int = "hello" }',
        'pub fun main() { let x = 1 x = "hello" }',
        'pub fun main() { let x = 1 x += false }',
        'pub fun main() { let x = [1, "two"] }',
        'pub fun main() { let x = if true { 1 } else { "two" } }',
        'pub fun main() { if 1 { print(1) } }',
        'pub fun main() { print(1 + "two") }',
        'struct A { i: Int } pub fun main() { let v = A(i: true) }'
    )) {
        Set-Content $file $bad -Encoding utf8NoBOM
        $null = Assert-QiCommand $false 'QI4102' @('check','--no-cache','--json',$file)
        $null = Assert-QiCommand $false 'QI4102' @('build','--no-cache',$file,'-o',$bc)
        $null = Assert-QiCommand $false 'QI4102' @('build','--vm-compiler','--no-cache',$file,'-o',$bc)
    }
    if ($TypesOnly) { Write-Host "TYPE_CHECKS_OK $count"; return }
    $many = "$dir/many"
    [IO.Directory]::CreateDirectory($many) | Out-Null
    foreach ($i in 1..37) {
        [IO.File]::WriteAllText("$many/c$i.qi","pub fun main() { assert($i > 0) }")
    }
    $null = Assert-QiCommand $true 'passed=37 failed=0 discovered=37' @('test','--no-cache',$many)
    $doc = "$dir/demo.hzdoc"
    $txt = "$dir/demo.txt"
    $idx = "$dir/demo.context.json"
    [IO.File]::WriteAllText($txt,'🌧雨和语。行人到银行。')
    $index = @{schema='hzdoc.context/1'; text_sha256=(Get-FileHash $txt).Hash.ToLowerInvariant(); bindings=@(
        @{start=1;text='雨';pinyin='yu3';app='weather';sense='降水';wubi='FGHY';source='教学示例';phenomenon='水滴下落'},
        @{start=3;text='语';pinyin='yu3';app='speech';sense='语言'},
        @{start=5;text='行';pinyin='xing2';app='motion';sense='行走';wubi='TFHH'},
        @{start=9;text='行';pinyin='hang2';app='finance';sense='金融';wubi='TFHH'}
    )}
    $index | ConvertTo-Json -Depth 5 | Set-Content $idx -Encoding utf8NoBOM
    $null = Assert-QiCommand $true 'HZDOC_ENCODE_OK' @('hzdoc','encode',$txt,$doc,'--soa')
    $null = Assert-QiCommand $true '"text":"银行"' @('hzdoc','ime','yínháng')
    $null = Assert-QiCommand $true '"text":"行"' @('hzdoc','ime','wubi','TF')
    $null = Assert-QiCommand $true '"start":9' @('hzdoc','query',$txt,$idx,'háng')
    $null = Assert-QiCommand $true '"count":2' @('hzdoc','query',$txt,$idx,'yu3')
    $null = Assert-QiCommand $true '"kind":"teaching".*"can_execute":false' @('hzdoc','query',$doc,$idx,'yu','weather')
    $null = Assert-QiCommand $true '"start":9.*"pinyin":"hang2"' @('hzdoc','query',$doc,$idx,'wubi','tfhh','finance')
    $null = Assert-QiCommand $true '"text":"银行"' @('hzdoc','find',$doc,'yin2hang2')
    $damaged = [IO.File]::ReadAllBytes($doc)
    $damaged[80] = $damaged[80] -bxor 1
    [IO.File]::WriteAllBytes("$dir/damaged.hzdoc",$damaged)
    $rows = (Assert-QiCommand $false '"error":65' @('hzdoc','batch',$doc,"$dir/damaged.hzdoc",$txt)) -split '\r?\n' | ConvertFrom-Json
    if ($rows.Count -ne 3 -or !$rows[0].ok -or $rows[1].ok -or !$rows[2].ok -or $rows[2].index -ne 2 -or $rows[0].text -cne $rows[2].text) { throw 'Batch integrity' }
    $null = Assert-QiCommand $false 'invalid or unreadable' @('check','--no-cache',"$dir/damaged.hzdoc")
    $index.bindings[0].start = 0
    $index | ConvertTo-Json -Depth 5 | Set-Content $idx -Encoding utf8NoBOM
    $null = Assert-QiCommand $false 'Invalid hzdoc.context' @('hzdoc','query',$doc,$idx,'yu')
    $policy = "$root/policies/ai_agent_security_pack.qi"
    $gold = Get-Content "$root/policies/golden_ai_agent_security_pack.jsonl"
    $data = "$dir/data.jsonl"
    $null = Assert-QiCommand $true 'BUILD_OK' @('build','--no-cache',$policy,'-o',$bc)
    foreach ($jobs in '1','4') {
        $cmd = @('replay','--artifact',$bc,'--dataset',$data,'--jobs',$jobs,'--json')
        $gold | Set-Content $data
        $null = Assert-QiCommand $true '"passed":26' $cmd
        foreach ($key in 'risk_level','policy_version','reason','rule_id','computed_total_usd','allow') {
            $changed = foreach ($row in $gold) {
                $obj = ConvertFrom-Json $row -AsHashtable
                if ($key -eq 'allow') { $obj.expected.allow = !$obj.expected.allow } else { $obj.expected[$key] = 'WRONG' }
                ConvertTo-Json $obj -Depth 10 -Compress
            }
            $changed | Set-Content $data
            $null = Assert-QiCommand $false '"failed":26' $cmd
        }
        foreach ($invalid in ' ','not JSON','{}','{"args":[]}','{"args":[],"expected":true,}',($gold[0]+' garbage'),($gold[0]+[char]10+'invalid')) {
            Set-Content $data $invalid
            $null = Assert-QiCommand $false '"ok":false' $cmd
        }
    }
    $empty = New-Item -ItemType Directory "$dir/empty"
    $null = Assert-QiCommand $false 'TEST_|ERR' @('test', $empty.FullName)
    Set-Content "$empty/missing.qi" 'pub fun sanity() { assert(false) }'
    $null = Assert-QiCommand $false 'failed=1' @('test', $empty.FullName)
    Set-Content $file 'pub fun main() { print("PARTIAL") let i=0 while i < 10000 { i=i+1 } }'
    $null = Assert-QiCommand $true 'BUILD_OK' @('build',$file,'-o',$bc)
    foreach ($mode in 'run','run-artifact') {
        $path = if ($mode -eq 'run') {$file} else {$bc}
        $output = Assert-QiCommand $false 'ERR_VM' @($mode,$path,'--max-instructions','15')
        if ($output.Contains('PARTIAL')) { throw 'Leaked stdout on VM failure' }
    }
    foreach ($v in '18','abc') {
        $null = Assert-QiCommand $false 'version' @('build',$file,'--artifact-version',$v,'-o',$bc)
    }
    Set-Content $file 'pub fun main() { print(42) }'
    foreach ($v in 16,17) {
        $null = Assert-QiCommand $true "ver=$v" @('build',$file,'--artifact-version',"$v",'-o',$bc)
        if ([BitConverter]::ToUInt16([IO.File]::ReadAllBytes($bc),6) -ne $v) {throw 'CLI version mismatch'}
        & "$Bin/qi_bootstrap_runner.exe" compile "$Bin/qic_v2.lybc" $file $bc $v 1
        if ($LASTEXITCODE -or [BitConverter]::ToUInt16([IO.File]::ReadAllBytes($bc),6) -ne $v) {throw 'Runner version mismatch'}
    }
    $pcc = @('pcc-bench',"$root/libraries/qi_ext/agent_core/src/lib.qi",'--fn','transition_task_state')
    $null = Assert-QiCommand $true 'items=1024 simd_rounds=5 scalar_rounds=5' ($pcc + @('--items','1024','--iters','5'))
    $null = Assert-QiCommand $false 'invalid' ($pcc + @('--typo','1'))
    foreach ($iters in '0','xyz','-1') {
        $null = Assert-QiCommand $false 'iters' @('bench',$file,'--fn','main','--iters',$iters)
    }
    $null = Assert-QiCommand $true 'last_val=50' @('bench',"$PSScriptRoot/bench/latency.qi",'--fn','shipping','--iters','5000','--arg0','42')
    $cpu = (Assert-QiCommand $true '"available":' @('cpu-info')) | ConvertFrom-Json
    if ($cpu.available -gt $cpu.logical -or $cpu.replay_limit -gt $cpu.available -or $cpu.replay_limit -lt 1) {throw 'CPU limits'}
    $gold * 200 | Set-Content $data
    $null = Assert-QiCommand $true 'BUILD_OK' @('build','--no-cache',$policy,'-o',$bc)
    $auto = (Assert-QiCommand $true '"passed":5200' @('replay','--artifact',$bc,'--dataset',$data,'--json')) | ConvertFrom-Json
    if ($auto.jobs -gt $cpu.available -or $auto.jobs -lt 1) {throw 'Invalid automatic job count'}
    foreach ($jobs in '0','-5','abc','9999999999999999999999') {
        $null = Assert-QiCommand $false '.*' @('replay','--artifact',$bc,'--dataset',$data,'--jobs',$jobs)
    }
    $cases = @(
        @('单价为35，数量为3，商品总价是单价乘上数量，运费是8。如果商品总价达到100，运费就是0。应付金额是商品总价加上运费，输出应付金额。','105'),
        @('单价35，数量2，商品总价单价乘上数量，运费8。如果商品总价达到100，就把运费改成0。输出商品总价加上运费。','78'),
        @('温度25，阈值20。如果温度超过阈值，输出“高，温。”，否则输出“正常”。','高，温。'),
        @('班级人数为40，缺勤人数是2，出勤人数为班级人数减去缺勤人数，然后显示出勤人数。','38'),
        @('距离为1.5，时间为0.5，确认距离除以时间等于3.0。输出距离。','1.5'),
        @('标题“行人，银行。”，显示标题。','行人，银行。'),
        @('结冰温度-2，温度为1，温度改成温度减去3。确认温度等于结冰温度。输出温度。','-2'),
        @('让订单金额等于99。如果订单金额至少100，就显示“免运费”，否则输出“需付运费”。','需付运费'),
        @('把单价设为35。把数量设为3。把总价设为单价乘以数量。如果总价不低于100，就输出“免运费”，否则输出“需付运费”。','免运费'),
        @('把金额设为100。把运费设为8。如果金额达到100，就把运费改为0。输出金额加上运费。','100'),
        @('把会员设为真。把总价设为80。如果会员并且总价不少于80，就输出“免运费”，否则输出“需付运费”。','免运费'),
        @('把名字设为“单价乘以数量，否则。你好”。输出名字。','单价乘以数量，否则。你好'),
        @('输出1加上2乘以3。','7'),
        @('把数量设为2。把数量上限设为4。确认数量小于数量上限。输出数量上限。','4'),
        @('pub fun main() { let price = 35 let count = 3 if price*count >= 100 { print("免运费") } else { print("需付运费") } }','免运费')
    )
    foreach ($case in $cases) {
        Set-Content $file $case[0]
        $actual = Assert-QiCommand $true '.' @('run','--no-cache',$file)
        if ($actual -cne $case[1]) {throw "Unexpected sentence result $actual"}
        $null = Assert-QiCommand $true 'BUILD_OK' @('build','--vm-compiler',$file,'-o',$bc)
        $actual = Assert-QiCommand $true '.' @('run-artifact',$bc)
        if ($actual -cne $case[1]) {throw "VM sentence result $actual"}
    }
    foreach ($bad in '温度25，温度26。','温度25，修改温度。','温度为25，温度改成“热”。','温度25。如果温度小于30，风速为3。','如果价格差不多，就输出“可以”。','把单价设为15。把单价改为“文本”。','输出“未闭合。','输出还没定义的值。') {
        Set-Content $file $bad
        $null = Assert-QiCommand $false 'QI4802|QI4102' @('check','--json','--no-cache',$file)
    }
    Set-Content $file 'struct R { name: String scores: List<Int> } pub fun evaluate() -> R { return R(name: "你好", scores: [1, 2]) }'
    $null = Assert-QiCommand $true 'BUILD_OK' @('build',$file,'-o',$bc)
    foreach ($jobs in '1','4') {
        $cmd = @('replay','--artifact',$bc,'--dataset',$data,'--jobs',$jobs,'--json')
        $nested = '{"id":"nested","function":"evaluate","args":[],"expected":{"scores":[1,2],"name":"\u4f60\u597d"}}'
        Set-Content $data $nested
        $null = Assert-QiCommand $true '"passed":1' $cmd
        Set-Content $data $nested.Replace('scores','scor\u0065s').Replace('name','nam\u0065')
        $null = Assert-QiCommand $true '"passed":1' $cmd
        Set-Content $data $nested.Replace('[1,2]','[1,3]')
        $null = Assert-QiCommand $false 'line=1 id="nested" mismatch expected field=expected\["scores"\]\[1\]' $cmd
        foreach ($bad in $nested.Replace('[1,2]','[2,1]'),$nested.Replace('[1,2]','[true,2]'),$nested.Replace('"scores":','"scores":[],"scores":'),$nested.Replace('"scores":','"extra":1,"scores":')) {
            Set-Content $data $bad
            $null = Assert-QiCommand $false '"failed":1' $cmd
        }
        Set-Content $data '{"function":"evaluate","args":[]}'
        $null = Assert-QiCommand $true '"passed":1' ($cmd + '--execute-only')
    }
    # Verify generated Jin bridge enforces fail-closed non-empty multi-key CSV on .qicart v3
    $br = "$dir/sg_bridge.lyi"
    $null = Assert-QiCommand $true '.*' @('bindgen',"$root/libraries/qi_ext/speech_guard/src/lib.qi",'--lang','jin-bridge','-o',$br)
    $brTxt = [IO.File]::ReadAllText($br)
    if ($brTxt -notmatch 'tk_any' -or $brTxt -notmatch 'tk_match') { throw 'Generated jin-bridge missing fail-closed CSV check for .qicart v3' }
    $count++
    # Verify hzdoc.context/2 verify + series unit conversion & scientific formatting
    $widx = "$dir/world.context.json"
    $wobj = @{
        schema='hzdoc.context/2'
        text_sha256=(Get-FileHash $txt).Hash.ToLowerInvariant()
        objects=@(@{
            id='probe'; name='Probe'; kind='sensor'; source='regression-test'; images=@()
            properties=@(@{
                id='dist'; quantity='length'; unit='m'
                observations=@(
                    @{value=1250000000000000.0; unit='m'; method='sensor'; source='test'; observer='ci'; time='2026-12-20T00:00:00Z'},
                    @{value=0.00000000015; unit='m'; method='sensor'; source='test'; observer='ci'; time='2026-12-20T00:00:01Z'}
                )
            })
        })
        bindings=@(@{start=1; text='雨'; pinyin='yu3'; app='test'; sense='s'; object_id='probe'; property_id='dist'})
    }
    $wobj | ConvertTo-Json -Depth 8 | Set-Content $widx -Encoding utf8NoBOM
    $null = Assert-QiCommand $true '"verified":true' @('hzdoc','verify',$doc,$widx)
    $null = Assert-QiCommand $true '"unit":"mm".*e' @('hzdoc','series',$doc,$widx,'probe','dist','mm')
    # Wuma v60 fixes: Chinese keyword `令` alias for `let`, @布局(c) struct return ABI, and QI4801/QI4802 static interval/dead-arm audits
    Set-Content $file '公开 函数 主函数() { 令 甲: 整数 = 20 令 乙 = 22 断言(甲 + 乙 == 42) 打印(甲 + 乙) }' -Encoding utf8NoBOM
    $actual = Assert-QiCommand $true '^\s*42\s*$' @('run','--no-cache',$file)
    $null = Assert-QiCommand $true 'BUILD_OK' @('build','--vm-compiler','--no-cache',$file,'-o',$bc)
    $actual = Assert-QiCommand $true '^\s*42\s*$' @('run-artifact',$bc)
    Set-Content $file @'
@布局(c, 大小 = 32)
公开 结构体 机制权重 {
    基础: 整数
    协同: 整数
    记忆: 整数
    探索: 整数
}
公开 策略表 裁决机制动态权重(分: 整数, 级: 整数) -> 机制权重 {
    当 分 >= 90 且 级 >= 2 => 机制权重(基础: 2, 协同: 4, 记忆: 4, 探索: 0)
    当 分 >= 90 => 机制权重(基础: 2, 协同: 2, 记忆: 3, 探索: 3)
    默认 => 机制权重(基础: 4, 协同: 2, 记忆: 2, 探索: 2)
}
公开 函数 主函数() {
    令 w = 裁决机制动态权重(95, 2)
    断言(w.基础 + w.协同 + w.记忆 + w.探索 == 10)
    打印(w.协同)
}
'@ -Encoding utf8NoBOM
    $null = Assert-QiCommand $true '^\s*4\s*$' @('run','--no-cache',$file)
    $null = Assert-QiCommand $true '.*' @('bindgen',$file,'--lang','jin-bridge','-o',$br)
    $wBrTxt = [IO.File]::ReadAllText($br)
    if ($wBrTxt -notmatch '32 bytes' -or $wBrTxt -notmatch '16B in -> 32B out') { throw "Unexpected struct-return bindgen output: $wBrTxt" }
    $count++
    foreach ($badPol in @(
        '公开 策略表 f(分: 整数) -> 整数 { 当 分 >= 100 且 分 <= 50 => 1 默认 => 0 }',
        '公开 策略表 f(分: 整数) -> 整数 { 当 分 在 80..20 => 1 默认 => 0 }',
        '公开 策略表 f(分: 整数) -> 整数 { 当 分 >= 90 => 2 当 分 >= 90 => 1 默认 => 0 }',
        '公开 策略表 f(分: 整数, 级: 整数) -> 整数 { 当 分 >= 50 且 分 <= 100 => 2 当 分 >= 60 且 分 <= 80, 级 == 1 => 1 默认 => 0 }'
    )) {
        Set-Content $file $badPol -Encoding utf8NoBOM
        $null = Assert-QiCommand $false 'QI4801|QI4802' @('check','--no-cache','--json',$file)
    }
    Write-Host "QI_CORRECTNESS_OK checks=$count"
} finally {
    if ((Split-Path $dir -Leaf) -match '^qi-correctness-[a-f0-9-]{36}$') { Remove-Item -LiteralPath $dir -Recurse -Force }
}
