# Release builds keep warnings and errors but drop info and debug logging,
# which can include text Flick typed for the user.
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
    public static int i(...);
}

# Vosk uses JNA direct mapping. Native entry points are resolved by name.
-keep class com.sun.jna.** { *; }
-keep class org.vosk.** { *; }
# JNA's helpers for desktop windows name AWT, which Android doesn't have. Nothing here calls them.
-dontwarn java.awt.**
