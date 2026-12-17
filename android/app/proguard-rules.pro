# Release builds keep warnings and errors but drop info and debug logging,
# which can include text Swoop typed for the user.
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
    public static int i(...);
}
