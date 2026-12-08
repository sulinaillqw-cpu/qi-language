//! Map templates use the same generic expansion and ordinary Qi operators.
pub(super) const SOURCE: &str = r#"
struct MapEntry<K,V> { key: K
value: V }
struct Map<K,V> { entries: List<MapEntry<K,V>> }
fun map_new<K,V>() -> Map<K,V> {
    return Map<K,V>(entries: List<MapEntry<K,V>>())
}
fun map_length<K,V>(map: Map<K,V>) -> Int {
    return list_length(map.entries)
}
fun map_contains<K,V>(map: Map<K,V>, key: K) -> Bool {
    for i in 0..list_length(map.entries) {
        if list_get(map.entries, i).key == key { return true }
    }
    return false
}
fun map_get<K,V>(map: Map<K,V>, key: K, fallback: V) -> V {
    for i in 0..list_length(map.entries) {
        let entry = list_get(map.entries, i)
        if entry.key == key { return entry.value }
    }
    return fallback
}
fun map_put<K,V>(map: Map<K,V>, key: K, value: V) -> Map<K,V> {
    for i in 0..list_length(map.entries) {
        let entry = list_get(map.entries, i)
        if entry.key == key {
            let replacement = MapEntry<K,V>(key: key, value: value)
            return Map<K,V>(entries: list_set(map.entries, i, replacement))
        }
    }
    let added = MapEntry<K,V>(key: key, value: value)
    return Map<K,V>(entries: list_append(map.entries, added))
}
fun map_remove<K,V>(map: Map<K,V>, key: K) -> Map<K,V> {
    for i in 0..list_length(map.entries) {
        let entry = list_get(map.entries, i)
        if entry.key == key {
            return Map<K,V>(entries: list_remove(map.entries, i))
        }
    }
    return map
}
fun map_keys<K,V>(map: Map<K,V>) -> List<K> {
    let out = List<K>()
    for i in 0..list_length(map.entries) {
        out = list_append(out, list_get(map.entries, i).key)
    }
    return out
}
fun map_values<K,V>(map: Map<K,V>) -> List<V> {
    let out = List<V>()
    for i in 0..list_length(map.entries) {
        out = list_append(out, list_get(map.entries, i).value)
    }
    return out
}
fun map_merge<K,V>(base: Map<K,V>, overlay: Map<K,V>) -> Map<K,V> {
    let out = base
    for i in 0..list_length(overlay.entries) {
        let entry = list_get(overlay.entries, i)
        out = map_put<K,V>(out, entry.key, entry.value)
    }
    return out
}
fun map_filter<K,V>(map: Map<K,V>, pred: fun(K, V) -> Bool) -> Map<K,V> {
    let out = List<MapEntry<K,V>>()
    for i in 0..list_length(map.entries) {
        let entry = list_get(map.entries, i)
        if pred(entry.key, entry.value) {
            out = list_append(out, entry)
        }
    }
    return Map<K,V>(entries: out)
}
fun map_map_values<K,V,U>(map: Map<K,V>, transform: fun(V) -> U) -> Map<K,U> {
    let out = List<MapEntry<K,U>>()
    for i in 0..list_length(map.entries) {
        let entry = list_get(map.entries, i)
        let mapped = MapEntry<K,U>(key: entry.key, value: transform(entry.value))
        out = list_append(out, mapped)
    }
    return Map<K,U>(entries: out)
}
"#;

/// Primitive keys use the same equality rules inside one bounded native scan.
/// The first call in each body is renamed to a private AST-only intrinsic.
pub(super) const PRIMITIVE_SOURCE: &str = r#"
fun map_contains<K,V>(map: Map<K,V>, key: K) -> Bool {
    let index = find_key(map.entries, key)
    return index >= 0
}
fun map_get<K,V>(map: Map<K,V>, key: K, fallback: V) -> V {
    let index = find_key(map.entries, key)
    if index >= 0 { return list_get(map.entries, index).value }
    return fallback
}
fun map_put<K,V>(map: Map<K,V>, key: K, value: V) -> Map<K,V> {
    let index = find_key(map.entries, key)
    let replacement = MapEntry<K,V>(key: key, value: value)
    if index >= 0 { return Map<K,V>(entries: list_set(map.entries, index, replacement)) }
    return Map<K,V>(entries: list_append(map.entries, replacement))
}
fun map_remove<K,V>(map: Map<K,V>, key: K) -> Map<K,V> {
    let index = find_key(map.entries, key)
    if index >= 0 { return Map<K,V>(entries: list_remove(map.entries, index)) }
    return map
}
"#;

/// Core generic `Option<T>` and `Result<T, E>` prelude enums, injected unless
/// the user program defines its own `Option` or `Result` declaration.
pub(super) const OPTION_RESULT_SOURCE: &str = r#"
enum Option<T> {
    Some(T)
    None
}
enum Result<T, E> {
    Ok(T)
    Err(E)
}
"#;

pub(super) fn is_function(name: &str) -> bool {
    matches!(
        name,
        "map_new"
            | "map_length"
            | "map_contains"
            | "map_get"
            | "map_put"
            | "map_remove"
            | "map_keys"
            | "map_values"
            | "map_merge"
            | "map_filter"
            | "map_map_values"
    )
}
