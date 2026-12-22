' Makes a QR code for a short text such as an address: rows of 0 (light) and 1 (dark).
' Bytes only, medium error correction and at most 106 characters, which needs neither
' version information nor blocks of different sizes. Invalid when the text is too long.
function MakeQr(text as string) as object
    bytes = CreateObject("roByteArray")
    bytes.fromAsciiString(text)
    ' For each size: blocks, data bytes in each, correction bytes in each.
    sizes = [[1, 16, 10], [1, 28, 16], [1, 44, 26], [2, 32, 18], [2, 43, 24], [4, 27, 16]]
    version = 0
    for index = sizes.count() - 1 to 0 step -1
        if bytes.count() <= sizes[index][0] * sizes[index][1] - 2 then version = index + 1
    end for
    if version = 0 then return invalid
    stream = QrStream(QrData(bytes, sizes[version - 1][0] * sizes[version - 1][1]), sizes[version - 1])
    return QrDraw(stream, version)
end function

' A 4-bit marker for "bytes", the length, the text, and padding up to the full size.
function QrData(bytes as object, capacity as integer) as object
    data = [&h40 or (bytes.count() >> 4)]
    held = bytes.count() and 15
    for each value in bytes
        data.push((held << 4) or (value >> 4))
        held = value and 15
    end for
    data.push(held << 4)
    padding = &hEC
    while data.count() < capacity
        data.push(padding)
        padding = &hFD - padding
    end while
    return data
end function

function BitXor(one as integer, other as integer) as integer
    return (one or other) - (one and other)
end function

' Adds the error correction, and mixes the blocks as the standard asks.
function QrStream(data as object, size as object) as object
    powers = []
    logs = CreateObject("roArray", 256, false)
    value = 1
    for index = 0 to 254
        powers.push(value)
        logs[value] = index
        value = value << 1
        if value > 255 then value = BitXor(value, &h11D)
    end for

    generator = [1]
    for degree = 0 to size[2] - 1
        product = []
        for index = 0 to generator.count()
            term = 0
            if index < generator.count() then term = generator[index]
            if index > 0 and generator[index - 1] <> 0 then term = BitXor(term, powers[(logs[generator[index - 1]] + degree) mod 255])
            product.push(term)
        end for
        generator = product
    end for

    corrections = []
    for block = 0 to size[0] - 1
        rest = []
        for index = 1 to size[2]
            rest.push(0)
        end for
        for index = 0 to size[1] - 1
            factor = BitXor(data[block * size[1] + index], rest.shift())
            rest.push(0)
            if factor <> 0
                for place = 0 to size[2] - 1
                    if generator[place + 1] <> 0 then rest[place] = BitXor(rest[place], powers[(logs[factor] + logs[generator[place + 1]]) mod 255])
                end for
            end if
        end for
        corrections.push(rest)
    end for

    stream = []
    for index = 0 to size[1] - 1
        for block = 0 to size[0] - 1
            stream.push(data[block * size[1] + index])
        end for
    end for
    for index = 0 to size[2] - 1
        for block = 0 to size[0] - 1
            stream.push(corrections[block][index])
        end for
    end for
    return stream
end function

function QrDraw(stream as object, version as integer) as object
    width = 17 + 4 * version
    ' -1 marks what is still free.
    rows = []
    for y = 0 to width - 1
        row = []
        for x = 0 to width - 1
            row.push(-1)
        end for
        rows.push(row)
    end for

    for each corner in [[0, 0], [width - 7, 0], [0, width - 7]]
        for y = -1 to 7
            for x = -1 to 7
                if corner[0] + x >= 0 and corner[0] + x < width and corner[1] + y >= 0 and corner[1] + y < width
                    dark = 0
                    if x >= 0 and x <= 6 and y >= 0 and y <= 6
                        if x = 0 or x = 6 or y = 0 or y = 6 or (x >= 2 and x <= 4 and y >= 2 and y <= 4) then dark = 1
                    end if
                    rows[corner[1] + y][corner[0] + x] = dark
                end if
            end for
        end for
    end for
    for index = 8 to width - 9
        rows[6][index] = 1 - (index mod 2)
        rows[index][6] = 1 - (index mod 2)
    end for
    if version > 1
        middle = width - 7
        for y = -2 to 2
            for x = -2 to 2
                dark = 0
                if Abs(x) = 2 or Abs(y) = 2 or (x = 0 and y = 0) then dark = 1
                rows[middle + y][middle + x] = dark
            end for
        end for
    end if

    ' Medium correction with the checkerboard mask, in the standard's own code.
    layout = "101010000010010"
    for index = 0 to 14
        dark = Mid(layout, index + 1, 1).toInt()
        if index < 6
            rows[8][index] = dark
        else if index = 6
            rows[8][7] = dark
        else if index = 7
            rows[8][8] = dark
        else if index = 8
            rows[7][8] = dark
        else
            rows[14 - index][8] = dark
        end if
        if index < 7 then rows[width - 1 - index][8] = dark else rows[8][width - 15 + index] = dark
    end for
    rows[width - 8][8] = 1

    place = 0
    upwards = true
    column = width - 1
    while column > 0
        if column = 6 then column = 5
        for index = 0 to width - 1
            y = index
            if upwards then y = width - 1 - index
            for each x in [column, column - 1]
                if rows[y][x] = -1
                    dark = 0
                    if place < stream.count() * 8 then dark = (stream[Int(place / 8)] >> (7 - (place mod 8))) and 1
                    if (x + y) mod 2 = 0 then dark = 1 - dark
                    rows[y][x] = dark
                    place = place + 1
                end if
            end for
        end for
        upwards = not upwards
        column = column - 2
    end while
    return rows
end function
