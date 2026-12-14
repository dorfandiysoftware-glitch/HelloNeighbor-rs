"""IDAPython helper (IDA Pro 7.x-9.x with Hex-Rays): export the decompiled pseudocode of chosen functions
to a text file so it can be read and described in words. Nothing is written to the repo: keep the output
file local, it contains code of the game. Usage in IDA: File > Script file... and pick this file; it asks
for a text file with one hex address per line (a constructor or any function).

For each address it dumps the function, the functions it calls directly (depth 1) and, if the function
stores a vtable pointer into its object, the first VTABLE_SLOTS virtual functions of that vtable.
"""
import re
import idaapi, idc, idautils, ida_funcs, ida_hexrays, ida_kernwin, ida_bytes

VTABLE_SLOTS = 12
MAX_CALLEES = 12

def pseudo(ea):
    f = ida_funcs.get_func(ea)
    if not f:
        return "// no function at %x\n" % ea
    try:
        return str(ida_hexrays.decompile(f.start_ea)) + "\n"
    except Exception as e:
        return "// decompile failed at %x: %s\n" % (f.start_ea, e)

def vtable_of(f):
    # first `lea reg, [rip+X]` whose target looks like a table of code pointers
    ea = f.start_ea
    while ea < f.end_ea:
        if idc.print_insn_mnem(ea) == "lea" and idc.get_operand_type(ea, 1) in (idc.o_mem, idc.o_displ):
            tgt = idc.get_operand_value(ea, 1)
            if tgt and ida_funcs.get_func(idc.get_qword(tgt) if ida_bytes.is_loaded(tgt) else 0):
                return tgt
        ea = idc.next_head(ea)
    return None

def main():
    path = ida_kernwin.ask_file(0, "*.txt", "Text file with one hex address per line")
    if not path:
        return
    out_path = path + ".pseudo.txt"
    seen = set()
    with open(out_path, "w") as out:
        for line in open(path):
            m = re.search(r"[0-9a-fA-F]{5,}", line)
            if not m:
                continue
            ea = int(m.group(0), 16)
            f = ida_funcs.get_func(ea)
            if not f or f.start_ea in seen:
                continue
            seen.add(f.start_ea)
            out.write("//==== %x ====\n" % f.start_ea)
            out.write(pseudo(f.start_ea))
            callees = []
            for head in idautils.FuncItems(f.start_ea):
                for ref in idautils.CodeRefsFrom(head, 0):
                    g = ida_funcs.get_func(ref)
                    if g and g.start_ea != f.start_ea and g.start_ea not in callees and (g.end_ea - g.start_ea) > 40:
                        callees.append(g.start_ea)
            for c in callees[:MAX_CALLEES]:
                if c in seen:
                    continue
                seen.add(c)
                out.write("//---- callee %x ----\n" % c)
                out.write(pseudo(c))
            vt = vtable_of(f)
            if vt:
                out.write("//---- vtable %x ----\n" % vt)
                for i in range(VTABLE_SLOTS):
                    fn = idc.get_qword(vt + 8 * i)
                    g = ida_funcs.get_func(fn)
                    if not g or g.start_ea in seen:
                        continue
                    seen.add(g.start_ea)
                    out.write("//---- vfunc[%d] %x ----\n" % (i, g.start_ea))
                    out.write(pseudo(g.start_ea))
    ida_kernwin.info("written: " + out_path)

main()
