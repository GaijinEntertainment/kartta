/* The two names an MSVC-target archive misses under MinGW: the stack probe under MSVC's name, and the vtable of
 * vcruntime's type_info, which the Rust panic's C++ type descriptor points at. */
__asm__(".globl __chkstk\n__chkstk:\n  jmp ___chkstk_ms\n");
__asm__(".data\n.globl \"??_7type_info@@6B@\"\n\"??_7type_info@@6B@\":\n  .quad 0\n.text\n");
