# GNU readelf -hWrWs on stdin, followed by the pinned Rust LLD map.
function reject(reason) {
    print "Crabc closure: " reason > "/dev/stderr"
    failed = 1
}

FILENAME == "-" {
    if ($1 == "Machine:") {
        machine = (arch == "aarch64" ? $2 == "AArch64" : $NF == "X86-64")
    }
    if ($1 == "Symbol" && $2 == "table") {
        dynamic = ($3 == "'.dynsym'")
        if (dynamic) dynsym = 1
    }
    if ($7 == "UND" && $1 != "0:") {
        if (dynamic || !(($5 == "WEAK" && ($8 == "gettid" || $8 == "__cxa_thread_atexit_impl")) ||
                         (arch == "x86_64" && $5 == "GLOBAL" && $8 == "__tls_get_addr")))
            reject("unexpected undefined symbol " $8)
    }
    if ($1 == "Relocation" && $2 == "section") {
        if ($3 != "'.rela.dyn'") reject("unexpected relocation section " $3)
        expected_count += $8
    }
    if ($3 ~ /^R_/) {
        expected = arch == "aarch64" ? "R_AARCH64_RELATIVE" : "R_X86_64_RELATIVE"
        if ($3 != expected) reject("unexpected relocation " $3)
        relocations++
    }
    next
}

# Each live input section has an object or archive(member) before :(.section).
FILENAME == trace || /:\(/ {
    if (FILENAME == trace) {
        input = $0
        if (index(input, out "/build/xtty/") == 1 && input ~ /\/out\/rustc[a-zA-Z0-9]+\/symbols\.o$/) {
            symbols++
            next
        }
        if (traced[input]++) reject("duplicate linker input " input)
    } else {
        input = $5
        if (!sub(/:\(.*/, "", input)) {
            reject("unrecognized input row " $0)
            next
        }
        if (input == "<internal>" || seen[input]++) next
        if (owned && !(input in traced)) reject("live object absent from trace " input)
    }
    file = input
    sub(/\(.*/, "", file)
    member = substr(input, length(file) + 2)
    sub(/\)$/, "", member)
    # rustc names each member of libNAME-HASH.rlib after NAME-HASH.
    crate = file
    sub(/^.*\/lib/, "", crate)
    is_rust = sub(/\.rlib$/, ".", crate) && index(member, crate) == 1 &&
        (index(file, out "/") == 1 || index(file, lib "/") == 1)
    if (index(file, sys "/") == 1) {
        name = substr(file, length(sys) + 2)
        if (name ~ /^(rcrt1|crti|crtn)\.o$/ && member == "") kind = name
        else if (name == "libc.a" && member ~ /^c\.(c|crabc_core-[a-f0-9]+\.crabc_core)\.[a-f0-9]+-cgu\.[0-9]+\.rcgu\.o(\.rcgu\.o)?$/) kind = "crabc"
        else if (owned && name == "libc.a" && member ~ /^c\.core-[a-f0-9]+\.core\.[a-f0-9]+-cgu\.[0-9]+\.rcgu\.o\.rcgu\.o$/) kind = "crabc"
        else if (owned && name == "libc.a" && member ~ /^c\.crabc_allocator-[a-f0-9]+\.crabc_allocator\.[a-f0-9]+-cgu\.[0-9]+\.rcgu\.o\.rcgu\.o$/) kind = "allocator"
        else if (owned && name == "libc.a" && member == "mimalloc-v3.5.0-static.o") kind = "allocator"
        else if (owned && diagnostic && name == "libcrabc-unwind.a" && member == "crabc-unwind.o") kind = "provider"
        else if (!owned && name == "libc.a" && member == "mimalloc-v3.5.0-static.o") kind = "mimalloc"
        else if (!owned && name == "libunwind.a" && member ~ /^[a-f0-9]+-(UnwindRegistersRestore|UnwindRegistersSave|UnwindLevel1-gcc-ext|UnwindLevel1|libunwind)\.o$/) kind = "unwind"
        else kind = ""
    } else if (index(file, out "/") == 1 && file ~ /\/xtty\..*\.rcgu\.o$/ && member == "") {
        kind = "xtty"
    } else if (index(file, out "/") == 1 && file ~ /\/libxtty_engine-[a-f0-9]+\.rlib$/ && member ~ /(^|\/)(ghostty_zcu|compiler_rt)\.o$/) {
        kind = member
        sub(/^.*\//, "", kind)
    } else if (owned && file ~ /\/lib(unwind|panic_unwind)-/) {
        kind = ""
        if (diagnostic && is_rust && index(file, lib "/") == 1 && member ~ /-cgu\.[0-9]+\.rcgu\.o$/)
            kind = file ~ /\/libpanic_unwind-/ ? "panic" : "rust"
    } else if (owned && is_rust && member ~ /-cgu\.[0-9]+\.rcgu\.asm\.o$/) {
        kind = "forge-asm"
    } else if (is_rust && member ~ /\.rcgu\.o$/) {
        kind = "rust"
    } else kind = ""

    if (kind == "") reject("unexpected object " input)
    if (kind == "allocator" && member == "mimalloc-v3.5.0-static.o") {
        if (FILENAME == trace) traced_mimalloc = 1
        else live_mimalloc = 1
    }
    if (FILENAME == trace) next
    if (kind == "unwind") {
        sub(/^[a-f0-9]+-/, "", member)
        if (unwind[member]++) reject("duplicate unwind member " member)
    }
    counts[kind]++
    print kind "\t" input
}

END {
    if (owned && traced_mimalloc && !live_mimalloc) reject("discarded mimalloc allocator")
    if (owned && symbols != 1) reject("missing or repeated linker metadata")
    if (diagnostic && (counts["provider"] != 1 || !counts["panic"])) reject("missing owned panic runtime")
    if (!machine || !dynsym || !relocations || relocations != expected_count) reject("missing or mismatched ELF evidence")
    if (!counts["xtty"] || !counts["rust"] || !counts["crabc"] ||
        counts["rcrt1.o"] != 1 || counts["crti.o"] != 1 || counts["crtn.o"] != 1 ||
        counts["ghostty_zcu.o"] != 1 || counts["compiler_rt.o"] != 1 ||
        (owned ? !counts["allocator"] : counts["mimalloc"] != 1 || counts["unwind"] != 5))
        reject("incomplete or changed runtime inputs")
    exit failed
}
