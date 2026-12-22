sub init()
    look = Theme()
    m.name = AddText(m.top, "title", "", look.left, 150)
    m.count = AddText(m.top, "body", "", look.left, 166)
    m.count.color = look.quiet
    m.grid = Add(m.top, "MarkupGrid", {
        itemComponentName: "Card", translation: [look.left - 10, 226], itemSize: [240, 430], itemSpacing: [10, 12],
        numColumns: 7, numRows: 3, drawFocusFeedback: false, vertFocusAnimationStyle: "fixedFocus", visible: false
    })
    m.grid.observeField("itemFocused", "LoadMore")
    m.grid.observeField("itemSelected", "OnSelected")
    m.top.observeField("details", "Start")
    m.global.server.observeField("changes", "Renew")
end sub

sub Start()
    m.library = m.top.details.library
    title = "My List"
    if m.library <> invalid then title = m.library.name
    m.name.text = title
    m.count.translation = [Theme().left + m.name.boundingRect().width + 24, 166]
    m.known = {}
    m.total = -1
    LoadPage(0)
end sub

sub LoadPage(offset as integer)
    m.offset = offset
    if m.library <> invalid
        m.asked = AskGraph("Library", { "slug": m.library.slug, "page": PageOf(offset) }, "OnPage")
    else
        m.asked = AskGraph("Search", { "query": "", "favoritesOnly": true, "page": PageOf(offset) }, "OnPage")
    end if
end sub

' More titles arrive well before the remote gets to the end.
sub LoadMore()
    if m.asked <> invalid or m.grid.content = invalid then return
    count = m.grid.content.getChildCount()
    if count < m.total and m.grid.itemFocused > count - 21 then LoadPage(m.fetched)
end sub

function CardsOf(data as object) as object
    cards = []
    if m.library <> invalid
        for each item in data.playerLibrary.items
            cards.push(TitleCard(item, m.library.slug))
        end for
    else
        for each group in data.playerSearch.libraries
            if group.library.kind <> "MUSIC"
                for each item in group.items
                    cards.push(TitleCard(item, group.library.slug))
                end for
            end if
        end for
    end if
    return cards
end function

sub OnPage(event as object)
    if not IsAnswerTo(event, m.asked) then return
    m.asked = invalid
    answer = event.getData()
    if not answer.ok
        if m.grid.content = invalid then ShowNotice("That didn’t load", answer.message)
        return
    end if
    if m.library <> invalid
        m.total = answer.data.playerLibrary.totalCount
        ' A library that has gone, or that this person may no longer open.
    else
        m.total = answer.data.playerSearch.totalCount
    end if
    cards = CardsOf(answer.data)
    fresh = []
    for each card in cards
        if not m.known.doesExist(card.item.titleRef)
            m.known[card.item.titleRef] = true
            fresh.push(card)
        end if
    end for
    m.fetched = m.offset + 60
    if m.grid.content = invalid then m.grid.content = CreateObject("roSGNode", "ContentNode")
    m.grid.content.appendChildren(fresh)
    count = m.grid.content.getChildCount()
    ' A library that changed meanwhile can repeat titles. Stop there rather than ask forever.
    if fresh.count() = 0 then m.total = count
    if count = 0
        if m.library <> invalid
            ShowNotice(m.library.name + " is empty", "Titles appear here once your server has found them.")
        else
            ShowNotice("Save something for later", "Choose My List on any title to keep it here.")
        end if
        return
    end if
    if m.notice <> invalid then m.notice.visible = false
    m.count.text = m.total.toStr() + " titles"
    if m.total = 1 then m.count.text = "1 title"
    if not m.grid.visible
        m.grid.visible = true
        Focus(m.grid)
    end if
end sub

sub ShowNotice(title as string, text as string)
    if m.notice <> invalid then m.top.removeChild(m.notice)
    m.notice = AddNotice(m.top, 240, title, text)
    m.grid.visible = false
    m.count.text = ""
    Focus(m.top)
end sub

' After watching or marking something. Only the titles around the remote can have changed.
sub Renew()
    if m.known = invalid then return
    if m.library = invalid or m.grid.content = invalid or not m.grid.visible
        m.grid.content = invalid
        Start()
        return
    end if
    m.renewing = Int(m.grid.itemFocused / 60) * 60
    m.renewed = AskGraph("Library", { "slug": m.library.slug, "page": PageOf(m.renewing) }, "OnRenewed")
end sub

sub OnRenewed(event as object)
    answer = event.getData()
    if not IsAnswerTo(event, m.renewed) or not answer.ok or m.grid.content = invalid then return
    fresh = {}
    for each card in CardsOf(answer.data)
        fresh[card.item.titleRef] = card
    end for
    for index = m.renewing to m.renewing + 59
        old = m.grid.content.getChild(index)
        if old <> invalid
            card = fresh[old.item.titleRef]
            if card <> invalid and (card.watched <> old.watched or card.progress <> old.progress) then m.grid.content.replaceChild(card, index)
        end if
    end for
end sub

function FocusedCard() as object
    if m.grid.content = invalid then return invalid
    return m.grid.content.getChild(m.grid.itemFocused)
end function

sub OnSelected()
    card = FocusedCard()
    if card <> invalid then OpenScreen("TitleScreen", { librarySlug: card.item.librarySlug, titleSlug: card.item.titleSlug })
end sub

function onKeyEvent(key as string, press as boolean) as boolean
    if not press or not Has(m.grid) then return false
    card = FocusedCard()
    if card = invalid then return false
    if key = "play"
        OpenScreen("PlayerScreen", CardPlayback(card))
        return true
    else if key = "options"
        OnSelected()
        return true
    else if key = "back" and m.grid.itemFocused >= 7
        m.grid.jumpToItem = 0
        return true
    end if
    return false
end function
