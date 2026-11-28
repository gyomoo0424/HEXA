"""P03 acceptance writer. Run with Python inside the registered Linux image."""
import errno
import json
import os
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path("/work")
OUT = ROOT / "artifacts"
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
OFF = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
P = "http://schemas.openxmlformats.org/presentationml/2006/main"
A = "http://schemas.openxmlformats.org/drawingml/2006/main"
S = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
TYPES = "http://schemas.openxmlformats.org/package/2006/content-types"
SHEET = "application/vnd.openxmlformats-officedocument.spreadsheetml."
DECK = "application/vnd.openxmlformats-officedocument.presentationml."


def package(path, parts):
    with ZipFile(path, "x") as archive:
        for name, text in sorted(parts.items()):
            archive.writestr(ZipInfo(name, (2020, 1, 1, 0, 0, 0)), text.encode("utf8"), compress_type=ZIP_DEFLATED)


def links(*pairs):
    rows = [f'<Relationship Id="rId{i}" Type="{OFF}/{kind}" Target="{target}"/>' for i, (kind, target) in enumerate(pairs, 1)]
    return f'<Relationships xmlns="{REL}">{"".join(rows)}</Relationships>'


def content_types(overrides):
    defaults = '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
    rows = [f'<Override PartName="/{part}" ContentType="{kind}"/>' for part, kind in overrides.items()]
    return f'<Types xmlns="{TYPES}">{defaults}{"".join(rows)}</Types>'


def workbook(value):
    book = "xl/workbook.xml"
    sheet = "xl/worksheets/sheet1.xml"
    package(OUT / "counts.xlsx", {
        "[Content_Types].xml": content_types({book: SHEET + "sheet.main+xml", sheet: SHEET + "worksheet+xml"}),
        "_rels/.rels": links(("officeDocument", book)),
        book: f'<workbook xmlns="{S}" xmlns:r="{OFF}"><sheets><sheet name="Counts" sheetId="1" r:id="rId1"/></sheets></workbook>',
        "xl/_rels/workbook.xml.rels": links(("worksheet", "worksheets/sheet1.xml")),
        sheet: f'<worksheet xmlns="{S}"><dimension ref="A1:B2"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>HEXA P03</t></is></c></row><row r="2"><c r="B2"><v>{value}</v></c></row></sheetData></worksheet>',
    })


def presentation(value):
    namespaces = f'xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{OFF}"'
    group = '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>'
    def canvas(shape=""):
        return f'<p:cSld><p:spTree>{group}{shape}</p:spTree></p:cSld>'
    shape = f'<p:sp><p:nvSpPr><p:cNvPr id="2" name="Acceptance result"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="500000" y="500000"/><a:ext cx="7000000" cy="1000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="2800"/><a:t>HEXA P03: {value}</a:t></a:r></a:p></p:txBody></p:sp>'
    colors = dict(dk1="101010", lt1="FFFFFF", dk2="202530", lt2="EDF0F2", accent1="225588", accent2="338866", accent3="884422", accent4="884488", accent5="446688", accent6="777733", hlink="1144AA", folHlink="663399")
    palette = "".join(f'<a:{k}><a:srgbClr val="{v}"/></a:{k}>' for k,v in colors.items())
    fonts = '<a:latin typeface="Arial"/><a:ea typeface=""/><a:cs typeface=""/>'
    fill = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>'
    line = f'<a:ln w="12700">{fill}<a:prstDash val="solid"/></a:ln>'
    effect = '<a:effectStyle><a:effectLst/></a:effectStyle>'
    theme = f'<a:theme xmlns:a="{A}" name="HEXA"><a:themeElements><a:clrScheme name="HEXA">{palette}</a:clrScheme><a:fontScheme name="Standard"><a:majorFont>{fonts}</a:majorFont><a:minorFont>{fonts}</a:minorFont></a:fontScheme><a:fmtScheme name="Standard"><a:fillStyleLst>{fill*3}</a:fillStyleLst><a:lnStyleLst>{line*3}</a:lnStyleLst><a:effectStyleLst>{effect*3}</a:effectStyleLst><a:bgFillStyleLst>{fill*3}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>'
    master = "ppt/slideMasters/slideMaster1.xml"
    layout = "ppt/slideLayouts/slideLayout1.xml"
    slide = "ppt/slides/slide1.xml"
    pres = "ppt/presentation.xml"
    color_map = 'bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" ' + " ".join(f'{k}="{k}"' for k in list(colors)[4:])
    parts = {
        "[Content_Types].xml": content_types({pres:DECK+"presentation.main+xml", slide:DECK+"slide+xml",
            master:DECK+"slideMaster+xml", layout:DECK+"slideLayout+xml", "ppt/theme/theme1.xml":"application/vnd.openxmlformats-officedocument.theme+xml"}),
        "_rels/.rels":links(("officeDocument",pres)),
        pres: f'<p:presentation {namespaces}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>',
        "ppt/_rels/presentation.xml.rels":links(("slideMaster","slideMasters/slideMaster1.xml"),("slide","slides/slide1.xml")),
        master: f'<p:sldMaster {namespaces}>{canvas()}<p:clrMap {color_map}/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>',
        "ppt/slideMasters/_rels/slideMaster1.xml.rels":links(("slideLayout","../slideLayouts/slideLayout1.xml"),("theme","../theme/theme1.xml")),
        layout:f'<p:sldLayout {namespaces} type="blank" preserve="1">{canvas()}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>',
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels":links(("slideMaster","../slideMasters/slideMaster1.xml")),
        slide:f'<p:sld {namespaces}>{canvas(shape)}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>',
        "ppt/slides/_rels/slide1.xml.rels":links(("slideLayout","../slideLayouts/slideLayout1.xml")),
        "ppt/theme/theme1.xml":theme,
    }
    package(OUT / "summary.pptx", parts)


def check_isolation(fixture):
    prior = ROOT / "previous-run-marker"
    assert not prior.exists()
    prior.write_text("created by this writer")
    status = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines() if ":" in line)
    try:
        (ROOT / "inputs/references/p03-write-check").write_text("test")
    except OSError as error:
        readonly_errno = error.errno
    else:
        raise AssertionError("test input mount accepted a write")
    controls = {name:(Path("/sys/fs/cgroup") / name).read_text().strip()
                for name in ("cpu.max", "memory.max", "memory.swap.max", "pids.max")}
    filesystem = os.statvfs(ROOT)
    observed = dict(uid=os.getuid(), gid=os.getgid(), no_new_privs=int(status["NoNewPrivs"]),
        capabilities=int(status["CapEff"],16), bounded_capabilities=int(status["CapBnd"],16),
        root_readonly=bool(os.statvfs("/").f_flag & os.ST_RDONLY), readonly_input_errno=readonly_errno,
        interfaces=sorted(os.listdir("/sys/class/net")), routes=Path("/proc/net/route").read_text().splitlines()[1:],
        docker_socket_visible=Path("/var/run/docker.sock").exists(), host_canary_visible=Path(fixture["host_canary"]).exists(),
        synthetic_env_visible="HEXA_P03_SYNTHETIC_CANARY" in os.environ, previous_marker_visible_on_entry=False,
        capacity=filesystem.f_frsize*filesystem.f_blocks, cgroup=controls)
    assert observed["uid"] == observed["gid"] == 65534 and observed["no_new_privs"] == 1
    assert observed["capabilities"] == observed["bounded_capabilities"] == 0 and observed["root_readonly"]
    assert readonly_errno == errno.EROFS and observed["interfaces"] == ["lo"] and not observed["routes"]
    assert not any(observed[k] for k in ("docker_socket_visible","host_canary_visible","synthetic_env_visible"))
    return observed


def main():
    fixture = json.loads((ROOT/"inputs/references/values.json").read_text())
    observation = check_isolation(fixture)
    value = sum(fixture["counts"])
    (OUT/"result.txt").write_text(f"HEXA P03 {value}\n")
    (OUT/"inspection.json").write_text(json.dumps(observation, sort_keys=True, indent=2) + "\n")
    nested = OUT/"project/src"
    nested.mkdir(parents=True)
    (OUT/"project/README.md").write_text("Run src/count.py to reproduce the total.\n")
    (nested/"count.py").write_text(f"print(sum({fixture['counts']}))\n")
    workbook(value)
    presentation(value)
    print(json.dumps({"python_pid":os.getpid(),"sum":value,"generated":6}))


if __name__ == "__main__":
    main()
