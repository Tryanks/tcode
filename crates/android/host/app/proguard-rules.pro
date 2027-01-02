-keep class rs.fuju.FujuInput { *; }
-keep class rs.fuju.FujuClipboard { *; }
-keepclassmembers class com.tryanks.tcode.TcodeActivity {
    public *** tcode*(...);
    public com.tryanks.tcode.PreviewHost previewHost;
}
-keep class com.tryanks.tcode.PreviewHost {
    public void command(long, long, java.lang.String, java.lang.String, int, int, int, int);
}
