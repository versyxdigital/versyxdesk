import Foundation

/// Pure-Swift Apple Pencil spherical angle (`altitudeAngle` / `azimuthAngle`) & force converter
/// producing wire-exact Windows Ink `0x37 PenEvent` (`pressure: 0..=1024`, `tiltX`/`tiltY: -90..=90`,
/// `rotation: 0..=359`, `PEN_FLAG_BARREL`/`PEN_FLAG_ERASER`).
public enum ApplePencilMapper {
    public static func makePenEvent(
        monitorIndex: UInt32,
        desktopX: Int32,
        desktopY: Int32,
        phase: PenPhaseModel,
        force: Double,
        maximumPossibleForce: Double,
        altitudeAngleRadians: Double, // 0 = flat on screen, pi/2 = perpendicular
        azimuthAngleRadians: Double,  // angle in screen plane (+X right, +Y down)
        rollAngleRadians: Double = 0,
        barrelPressed: Bool = false,
        eraserActive: Bool = false
    ) -> PenEventModel {
        let pressure: UInt16
        if phase == .down || phase == .move {
            if maximumPossibleForce > 0 {
                let norm = max(0.0, min(1.0, force / maximumPossibleForce))
                pressure = UInt16((norm * 1024.0).rounded())
            } else {
                pressure = 512
            }
        } else {
            pressure = 0
        }

        let (tiltX, tiltY) = computeTiltDegrees(
            altitudeRadians: altitudeAngleRadians,
            azimuthRadians: azimuthAngleRadians
        )

        var flags: UInt8 = 0
        if barrelPressed { flags |= PenEventModel.flagBarrel }
        if eraserActive { flags |= PenEventModel.flagEraser | PenEventModel.flagInverted }

        var deg = Int((rollAngleRadians * 180.0 / Double.pi).rounded()) % 360
        if deg < 0 { deg += 360 }

        return PenEventModel(
            monitorIndex: monitorIndex,
            x: desktopX,
            y: desktopY,
            phase: phase,
            penFlags: flags,
            pressure: pressure,
            tiltX: tiltX,
            tiltY: tiltY,
            rotation: UInt16(deg)
        )
    }

    /// Converts Apple Pencil `altitude` (`0...pi/2`) and `azimuth` (in UIKit coordinates where
    /// `+X` is right and `+Y` is down) into Win32 `POINTER_PEN_INFO` `tiltX`/`tiltY` (`-90...90`°).
    public static func computeTiltDegrees(altitudeRadians: Double, azimuthRadians: Double) -> (tiltX: Int8, tiltY: Int8) {
        let alt = max(0.0, min(Double.pi * 0.5, altitudeRadians))
        let sinAlt = max(1e-6, sin(alt))
        let cosAlt = cos(alt)

        // Pen shaft vector projected onto screen plane points along azimuth.
        let tiltXRad = atan2(cosAlt * cos(azimuthRadians), sinAlt)
        let tiltYRad = atan2(cosAlt * sin(azimuthRadians), sinAlt)

        let tx = max(-90, min(90, Int((tiltXRad * 180.0 / Double.pi).rounded())))
        let ty = max(-90, min(90, Int((tiltYRad * 180.0 / Double.pi).rounded())))
        return (Int8(tx), Int8(ty))
    }
}
