# 函数值与闭包

函数类型写作 `fun(Int, String) -> Bool`。参数只有类型，返回部分可写 `-> Unit` 或省略。`fun(Int)` 与 `fun(Int) -> Unit` 使用同一个签名。闭包表达式的参数同时写名字和类型，返回类型可标注或推断。

```qi
fun make_offset(base: Int) -> fun(Int) -> Int {
    return fun(value: Int) { return base + value }
}

fun compose(first: fun(Int) -> Int, second: fun(Int) -> Int) -> fun(Int) -> Int {
    return fun(value: Int) -> Int { return first(second(value)) }
}

fun identity<T>(value: T) -> T { return value }

struct Holder { callback: fun(Int) -> Int }
enum Selection { Found(fun(Int) -> Int) }

fun main() {
    let offset = make_offset(3)
    let copied = offset
    offset = make_offset(100)
    assert(copied(4) == 7)

    let holder = Holder(callback: copied)
    assert(holder.callback(4) == 7)

    let callbacks = list_append(List<fun(Int) -> Int>(), copied)
    assert(list_get(callbacks, 0)(4) == 7)

    let named = map_put(Map<String,fun(Int) -> Int>(), "saved", copied)
    assert(map_get(named, "saved", offset)(4) == 7)

    match Selection::Found(copied) {
        Selection::Found(callback) => { assert(callback(4) == 7) }
    }

    let identity_int = identity<Int>
    let combined = compose(copied, identity_int)
    assert(combined(4) == 7)
    assert(make_offset(2)(4) == 6)

    let stringify = int_to_string
    assert(stringify(7) == "7")
    let ensure = assert
    ensure(true)
}
```

`let` 根据初值确定签名，之后可赋同签名的新函数值。函数参数、match 绑定和捕获仍为只读。参数与返回类型按完整结构匹配，名义类型沿用所属 schema 的身份。泛型函数使用 `identity<Int>` 这样的具体实例作为值。泛型的类型推断继续受现有推断范围和实例预算约束。

普通函数名和模块成员可以直接作为值。固定签名的标准库函数可直接引用。重载操作可用明确类型的闭包包装，使函数签名确定。

```qi
fun send(callback: fun(Int), value: Int) {
    callback(value)
}

fun main() {
    let print_number = fun(value: Int) { println(value) }
    send(print_number, 7)
}
```

闭包在创建时保存引用到的值。之后修改外层局部变量会影响后续外层读取，已创建闭包继续使用保存的值。保存的值可以包含结构体、枚举、List、Map 和其他函数值。创建函数返回后，捕获环境继续有效。

```qi
fun main() {
    let base = 3
    let saved = fun(value: Int) -> Int { return base + value }
    base = 100
    assert(saved(4) == 7)
}
```

调用先对被调用表达式求值一次，再从左到右求值参数。`holder.callback(argument())`、`list_get(callbacks, index())(argument())` 和 `factory()(argument())` 都遵守这个顺序。Map 的 `get` fallback 仍按普通实参求值，即使命中键也会求值 fallback。

函数值的相等比较产生 QI4201。函数签名不匹配产生 QI4102，参数个数不匹配产生 QI4006，修改捕获产生 QI4110。函数参数和存储位置使用具有值表示的类型，`Unit` 用于返回位置。

共享运行时把函数值绑定到创建它的 Program 身份。同一 Program 的后续调用可继续使用返回的函数值，跨 Program 使用产生受检错误。捕获环境计入值节点、槽位、深度、引用复制及执行预算，间接调用继续受调用深度和取消控制约束。函数签名使用现有有限 schema 政策，并按完整参数与返回签名复用。

函数值、List set/remove 及原生 Map 键扫描使用 v13 制品格式。当前读取链兼容 v10、v11、v12 和 v13。应用仍从已有 `main` 或 `app_main` 入口进入，调用业务函数时沿用宿主的受检 Program 与预算接口。
