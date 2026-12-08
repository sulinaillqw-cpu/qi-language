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
        "map_new" | "map_length" | "map_contains" | "map_get" | "map_put" | "map_remove"
    )
}
