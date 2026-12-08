/* the flash map is in the module doc of src/main.rs */
MEMORY {
    FLASH : ORIGIN = 0x00001000, LENGTH = 0x000EA000 - 0x00001000
    /* leave the first 8 bytes to the MBR's interrupt forwarding address */
    RAM   : ORIGIN = 0x20000008, LENGTH = 256K - 8
}
