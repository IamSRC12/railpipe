-keepattributes Signature,InnerClasses,EnclosingMethod,*Annotation*

# Keep JNA runtime classes and native bindings used by UniFFI
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { *; }
-dontwarn java.awt.**
-dontwarn com.sun.jna.**

# Keep generated UniFFI bindings verbatim
-keep class uniffi.railpipe_ffi.** { *; }
-keepclassmembers class uniffi.railpipe_ffi.** { *; }

# Keep RailPipe core callbacks and receivers
-keep class app.railpipe.core.** { *; }
-keep class app.railpipe.MainActivity { *; }
