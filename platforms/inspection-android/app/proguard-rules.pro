# Keep JNI entry points and native library bindings intact under R8/ProGuard.
-keep class dev.qi.inspection.NativeBridge {
    native <methods>;
    public static <methods>;
}
-keepclasseswithmembernames class * {
    native <methods>;
}
