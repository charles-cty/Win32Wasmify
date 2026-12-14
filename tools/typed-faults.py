"""Lower literal ACL2 fault forms in the pinned Sail source for both backends."""
from pathlib import Path
import re
import sys

# Wire values are shared with execute::FaultReason and support.FaultReason.
def convert(match):
    form = match.group(1).upper()
    if ':DE-EXCEPTION-SOURCE-OPERAND-ZERO' in form:
        reason = 1
    elif ':QUOTIENT-OVERFLOW' in form:
        reason = 2
    elif ':INSTRUCTION-LENGTH' in form:
        reason = 3
    elif form == ':UNALIGNED-LINEAR-ADDRESS':
        reason = 4
    elif ':GP' in form or form in (':EXECUTE-ONLY-CODE-SEGMENT', ':NON-WRITABLE-SEGMENT'):
        reason = 5
    elif ':UD' in form or form.startswith('(X86-ILLEGAL-INSTRUCTION '):
        reason = 6
    elif form in ('(:NM)', '(!FAULT NEW-FAULTS X86)') or ':NP ' in form:
        return match.group().replace('x86_fault', 'x86_model_error', 1)
    else:
        raise ValueError(f'Unknown architecture event {form}')
    return f'x86_fault(0x{reason:02x})'


root = Path(sys.argv[1])
for path in sorted(root.glob('*.sail')):
    source = path.read_text()
    if path.name == 'prelude.sail':
        source = source.replace('Emsg : string,', 'Emsg : string,\n\tX86Fault : bits(8),')
        source = source.replace("val x86_fault : forall ('a : Type). string", "val x86_fault : forall ('a : Type). bits(8)")
        source = source.replace('throw(Emsg("Fault: " + msg))', 'throw(X86Fault(msg))')
    if path.name == 'main.sail':
        source = source.replace('Emsg(msg) =>', 'X86Fault(reason) => { print_bits("Fault ", reason); return count },\n\t\t\tEmsg(msg) =>')
    source = re.sub(r'x86_fault\("((?:[^"\\]|\\.)*)"\)', convert, source)
    if 'x86_fault("' in source:
        raise ValueError(f'unconverted event in {path}')
    path.write_text(source)
