sub init()
    look = Theme()
    AddBackdrop()
    m.name = AddText(m.top, "title", "", look.left, 160, 1100)
    m.detail = AddText(m.top, "body", "", look.left, 226, 1100)
    m.detail.color = look.quiet
    m.summary = AddText(m.top, "body", "", look.left, 270, 1100, 2)
    m.rows = Add(m.top, "RowList", {
        itemComponentName: "Card", translation: [look.left - 10, 384], itemSize: [1824, 305], numRows: 3, itemSpacing: [0, 64],
        rowItemSpacing: [[12, 0]], showRowLabel: [true], rowLabelOffset: [[10, 12]], rowLabelColor: look.text,
        drawFocusFeedback: false, rowFocusAnimationStyle: "floatingFocus", vertFocusAnimationStyle: "fixedFocus", visible: false
    })
    m.rows.rowLabelFont = TextFont("heading")
    m.rows.observeField("rowItemFocused", "OnFocused")
    m.rows.observeField("rowItemSelected", "OnSelected")
    m.timer = AddTimer(60, "Load", true)
    m.timer.control = "start"
    m.global.server.observeField("changes", "Load")
    m.global.server.observeField("accounts", "Load")
    Load()
end sub

sub Load()
    m.asked = AskGraph("Home", {}, "OnHome")
end sub

sub OnHome(event as object)
    if not IsAnswerTo(event, m.asked) then return
    answer = event.getData()
    if not answer.ok
        ' Rows from a minute ago are better than none.
        if m.rows.content = invalid or not m.rows.visible then ShowNotice("That didn’t load", answer.message)
        return
    end if
    home = answer.data.playerHome
    ' Setting content again moves the focus to the start, so only do that when something changed.
    same = FormatJson(home)
    if same = m.shown then return
    m.shown = same
    content = CreateObject("roSGNode", "ContentNode")
    heights = []
    sizes = []
    AddRow(content, heights, sizes, "Continue watching", home.continueWatching, invalid)
    AddRow(content, heights, sizes, "Next up", home.nextUp, invalid)
    for each rail in home.recentRails
        if rail.library.kind <> "MUSIC" then AddRow(content, heights, sizes, "New in " + rail.library.name, rail.items, rail.library.slug)
    end for
    if heights.count() = 0
        m.rows.visible = false
        ShowNotice("Nothing here yet", "Add movies or shows in VOLT on your server, and they appear here.")
        return
    end if
    if m.notice <> invalid then m.notice.visible = false
    place = m.rows.rowItemFocused
    m.rows.rowHeights = heights
    m.rows.rowItemSize = sizes
    m.rows.content = content
    m.rows.visible = true
    if place <> invalid and place.count() = 2 and place[0] < content.getChildCount() and place[1] < content.getChild(place[0]).getChildCount() then m.rows.jumpToRowItem = place
    Focus(m.rows)
end sub

sub AddRow(content as object, heights as object, sizes as object, title as string, items as dynamic, librarySlug as dynamic)
    if items = invalid or items.count() = 0 then return
    row = content.createChild("ContentNode")
    row.title = title
    cards = []
    for each item in items
        if librarySlug = invalid then cards.push(EntryCard(item)) else cards.push(TitleCard(item, librarySlug))
    end for
    row.appendChildren(cards)
    if librarySlug = invalid
        heights.push(325)
        sizes.push([420, 325])
    else
        heights.push(430)
        sizes.push([240, 430])
    end if
end sub

sub ShowNotice(title as string, text as string)
    if m.notice <> invalid then m.top.removeChild(m.notice)
    m.notice = AddNotice(m.top, 384, title, text)
    m.shown = invalid
end sub

function CardAt(place as dynamic) as object
    if place = invalid or place.count() < 2 or m.rows.content = invalid then return invalid
    row = m.rows.content.getChild(place[0])
    if row = invalid then return invalid
    return row.getChild(place[1])
end function

sub OnFocused(event as object)
    card = CardAt(event.getData())
    if card = invalid then return
    m.name.text = card.name
    m.detail.text = card.detail
    m.summary.text = TextOr(card.item.summary, "")
    ShowBackdrop(card.item.backdropUrl)
end sub

sub OnSelected(event as object)
    card = CardAt(event.getData())
    if card = invalid then return
    if card.shape = "wide" then OpenScreen("PlayerScreen", CardPlayback(card)) else ShowDetails(card)
end sub

sub ShowDetails(card as object)
    OpenScreen("TitleScreen", { librarySlug: card.item.librarySlug, titleSlug: card.item.titleSlug })
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press or not Has(m.rows) then return false
    card = CardAt(m.rows.rowItemFocused)
    if card = invalid then return false
    if key = "play"
        OpenScreen("PlayerScreen", CardPlayback(card))
        return true
    else if key = "options"
        ShowDetails(card)
        return true
    else if key = "back" and m.rows.rowItemFocused[0] > 0
        m.rows.jumpToRowItem = [0, 0]
        return true
    end if
    return false
end function
