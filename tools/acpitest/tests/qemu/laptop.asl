/*
 * A laptop's lid and screen brightness for QEMU, which has neither: `./test.sh --smp 4
 * --acpi-table tools/acpitest/tests/qemu/laptop.aml` adds them as an SSDT. The lid closes
 * 70 seconds after start and opens again at 100 (the AML timer), so lid sleep and wake can
 * be seen (_PRW / _PSW: the lid as a wake-up source); the screen's brightness goes through the firmware's _BCL / _BCM / _BQC.
 * Build with `iasl laptop.asl` (Debian: acpica-tools).
 */
DefinitionBlock ("", "SSDT", 2, "SOLON", "LAPTOP", 1)
{
    Scope (\_SB)
    {
        Device (LID0)
        {
            Name (_HID, EisaId ("PNP0C0D"))
            // Opening the lid wakes the computer through GPE 0x18 (nothing raises it in QEMU;
            // it shows Solon arms the lid before sleeping: "the lid wakes the computer").
            Name (_PRW, Package (0x02) { 0x18, 0x03 })
            Name (LWAK, Zero)
            Method (_PSW, 1, NotSerialized) { LWAK = Arg0 }
            Method (_LID, 0, NotSerialized)
            {
                Local0 = (Timer / 10000000)
                If ((Local0 >= 70) && (Local0 < 100))
                {
                    Return (Zero)
                }
                Return (One)
            }
        }

        Device (GFX0)
        {
            Name (_ADR, 0x00020000)
            Method (_DOS, 1, NotSerialized) { }
            Device (LCD)
            {
                Name (_ADR, 0x0400)
                Name (BRTL, 80)
                Method (_BCL, 0, NotSerialized)
                {
                    Return (Package (0x0C) { 100, 40, 5, 10, 20, 30, 40, 50, 60, 70, 80, 100 })
                }
                Method (_BCM, 1, NotSerialized) { BRTL = Arg0 }
                Method (_BQC, 0, NotSerialized) { Return (BRTL) }
            }
        }
    }
}
