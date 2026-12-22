' A wide picture behind the top of a screen that fades into the page.
sub AddBackdrop()
    m.wide = Add(m.top, "Group", { visible: false })
    m.backdrop = Add(m.wide, "Poster", { translation: [640, 0], width: 1280, height: 720, loadWidth: 1280, loadHeight: 720, loadDisplayMode: "scaleToZoom", opacity: 0.45 })
    AddPicture(m.wide, "fade-side", 640, 0, 900, 720)
    AddPicture(m.wide, "fade-down", 640, 200, 1280, 520)
end sub

sub ShowBackdrop(path as dynamic)
    path = TextOr(path, "")
    if path = m.backdropPath then return
    m.backdropPath = path
    ShowPicture(m.backdrop, path)
    m.wide.visible = path <> ""
end sub
