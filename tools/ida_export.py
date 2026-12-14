"""IDAPython helper (IDA Pro 7.x-9.x with Hex-Rays): export the decompiled pseudocode of chosen functions
to a text file so it can be read and described in words. Nothing is written to the repo: keep the output
file local, it contains code of the game. Usage in IDA: File > Script file... and pick this file; it asks
for a text file with one line per function: `start [end]` in hex (end is optional).

For each address it dumps the function, the functions it calls directly (depth 1) and, if the function
stores a vtable pointer into its object, the first VTABLE_SLOTS virtual functions of that vtable.
"""
import re
import idaapi, idc, idautils, ida_funcs, ida_hexrays, ida_kernwin, ida_bytes

VTABLE_SLOTS = 12
MAX_CALLEES = 12

def fix_function(ea, end=None):
    """The statically loaded exe has many functions that IDA cut into 5-byte pieces (the decompiler then
    prints only JUMPOUT). Delete whatever overlaps and re-create the function with the given end (from
    .pdata) or with the end IDA derives from the control flow."""
    f = ida_funcs.get_func(ea)
    if f and f.start_ea == ea and (end is None or f.end_ea == end) and (f.end_ea - f.start_ea) > 16:
        return f
    limit = end if end else ea + 0x10
    cur = ea
    while cur < limit:
        g = ida_funcs.get_func(cur)
        if g:
            nxt = g.end_ea
            ida_funcs.del_func(g.start_ea)
            cur = max(nxt, cur + 1)
        else:
            cur += 1
    if end:
        # forget the wrong code/data split, re-disassemble the whole range, then make one function
        ida_bytes.del_items(ea, ida_bytes.DELIT_SIMPLE, end - ea)
        cur = ea
        while cur < end:
            n = idc.create_insn(cur)
            cur += n if n else 1
    ida_funcs.add_func(ea, end if end else idaapi.BADADDR)
    f2 = ida_funcs.get_func(ea)
    if f2:
        ida_funcs.reanalyze_function(f2)
        try:
            ida_hexrays.mark_cfunc_dirty(f2.start_ea)
        except Exception:
            pass
    return f2

def pseudo(ea, end=None):
    f = fix_function(ea, end)
    if not f:
        return "// no function at %x\n" % ea
    try:
        return str(ida_hexrays.decompile(f.start_ea, flags=ida_hexrays.DECOMP_NO_CACHE)) + "\n"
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
            if not re.search(r"[0-9a-fA-F]{5,}", line):
                continue
            nums = re.findall(r"[0-9a-fA-F]{5,}", line)
            ea = int(nums[0], 16)
            end = int(nums[1], 16) if len(nums) > 1 else None
            if ea in seen:
                continue
            seen.add(ea)
            out.write("//==== %x %s ====\n" % (ea, line.strip()))
            out.write(pseudo(ea, end))
            f = ida_funcs.get_func(ea)
            if not f:
                continue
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
