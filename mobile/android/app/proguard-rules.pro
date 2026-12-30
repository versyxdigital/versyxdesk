# VersyxDesk Android ProGuard / R8 Keep Rules

# Preserve JNA native dispatch and UniFFI callback/struct bindings.
-keep class com.sun.jna.** { *; }
-keep class * implements com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.Structure {
    public *;
}
-keep class uniffi.versyxdesk_mobile_core.** { *; }
-dontwarn java.awt.**
-dontwarn javax.swing.**

# Preserve native Oboe JNI bridge entry points.
-keep class digital.versyx.versyxdesk.audio.OboeNativeBridge {
    native <methods>;
}

# Preserve kotlinx.serialization generated serializers for vault/preferences models.
-keepattributes *Annotation*, InnerClasses
-keepclassmembers class digital.versyx.versyxdesk.core.** {
    *** Companion;
}
-keepclasseswithmembers class digital.versyx.versyxdesk.core.** {
    kotlinx.serialization.KSerializer serializer(...);
}
