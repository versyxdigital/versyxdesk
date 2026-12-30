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
-dontwarn org.codehaus.mojo.animal_sniffer.**
-dontwarn javax.annotation.**
-dontwarn java.lang.invoke.**

# Preserve native Oboe JNI bridge entry points.
-keep class digital.versyx.versyxdesk.audio.OboeNativeBridge {
    native <methods>;
}

# Preserve kotlinx.serialization generated serializers for vault, keymap, and companion DTOs.
-keepattributes *Annotation*, InnerClasses
-keepclassmembers class digital.versyx.versyxdesk.core.** {
    *** Companion;
}
-keepclasseswithmembers class digital.versyx.versyxdesk.core.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keepclassmembers class digital.versyx.versyxdesk.keymap.** {
    *** Companion;
}
-keepclasseswithmembers class digital.versyx.versyxdesk.keymap.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keepclassmembers class digital.versyx.versyxdesk.companion.** {
    *** Companion;
}
-keepclasseswithmembers class digital.versyx.versyxdesk.companion.** {
    kotlinx.serialization.KSerializer serializer(...);
}
