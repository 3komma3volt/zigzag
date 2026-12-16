# Satin Path

Satin Path sews a closed outline using stitch directions drawn across it. It uses ZigZag's existing satin generator and stitch settings; the outline, directions, and virtual divisions remain editable artwork.

## Draw and edit

1. Select a closed filled shape and choose **Satin** in the Stitch panel. Yellow lines show the way it's sewn now, about one a centimetre: drag an end of one with **Direct Selection (A)** or the Angle tool to turn the stitches there, between its neighbours. **Add Line**, in the panel's Direction row, puts another where there's most room, and **Reset** goes back to automatic (**Clear All** when the shape has divisions, which go too). A letter with arms, a bar or a hole (an A, an e, an O) works the same way: each line turns the stroke it's over, and no division is needed. To draw a new satin outline, choose **Pen (P) › Satin** and press Enter to close it and switch to **Angle**. Choosing another tool finishes the outline and keeps that tool active.
2. Press **G** to open the Angle tool. Choose **Stitch Direction** in the toolbar above the canvas, then click the satin to place a line along its stitches, or drag across the shape to draw a direction yourself (hold Shift for 15° steps). You can place its handles inside or outside the outline. ZigZag finds the intersections when it plans the stitches. Add more directions to steer stitches around a bend. A line over a part too wide for satin, which is filled, sets the way its rows run.
3. With **Select (V)** or **Direct Selection (A)**, select a satin shape. Purple lines with diamond handles show where automatic columns meet. Drag a diamond along the outline to change the angle, or drag the middle to move the join. With Direct Selection, hold **Option** (**Alt** on Windows or Linux) to move the outline point underneath a diamond. On a touch screen, use **Direct Selection** for a shared outline point and **Select** for its diamond. You can also press **G** and choose **Virtual Divisions**. Selecting a line leaves the stitches alone. The first edit turns any remaining suggested joins into editable magenta divisions so adjacent columns keep their boundaries. If you delete all the suggested joins, **Reset** brings them back. **Clear All** in the Stitch panel restores automatic satin.
   - If you see white dots and a **Stitches** bar, you're editing individual needle points. Choose **Virtual Divisions** on that bar to switch tools. If you have already changed the needle points, undo those edits first or keep a copy before discarding them.
   - In **Virtual Divisions**, double-click inside the shape to follow a stitch, or drag from edge to edge. For a hole, join the outer edge to the inner one.
   - ZigZag tries to place a yellow direction in each new region using the stitches that were there. If a region still needs one, choose **Stitch Direction** and draw across that region. Check **Issues** if the stitches still look unchanged.
4. Click a guide to select it. Shift-click guides in the current mode to add them to the selection or remove them from it. Switching modes clears the selection. With Direct Selection, Shift-clicking a different kind of guide starts a new selection. Drag either handle to edit it or drag the middle to move both handles. Double-click a satin with guides to reopen the direction editor. Esc cancels a gesture or returns to Selection.
5. With **Direct Selection (A)**, drag an end of a direction or its middle without changing tools. Double-click one for the Angle tool, which adds directions and has the divisions. While points of the outline are picked the directions are hidden: click the shape and they're back. With **View › Editable Stitch Direction** off they're drawn and the pointer goes through them.

Stitch directions are solid yellow lines, as a fill's direction line is. Each has a square point at either end to drag, and an arrow at its second. Virtual divisions are dashed magenta lines with diamond endpoints. Use the toolbar to swap, duplicate, or delete the selected guides together. The guide editor uses your configured shortcuts for Reverse Direction, Duplicate, and Delete. Delete and Backspace both work with the default Delete binding.

Without divisions, directions turn the columns ZigZag finds in the shape by itself. One along a stitch that's there changes nothing; one too steep turns the stitches as far as there's room, and at the very end of a stroke they stay along its end. When a line isn't used (it's off the shape, or the divisions don't make regions that can be sewn), **Issues** and the canvas say why, the line is red, and the others still count. A division that doesn't go through the shape is left out. Correct the guide on the canvas and the stitches update. Delete the guides to return to ordinary satin. Undo and redo include guide edits. Saving keeps the outline and guides in the SVG.

## Text

Text is drawn afresh as it's typed, so it has no directions of its own. **By Letter**, in the Lettering panel's Direction row, makes each letter a shape, an i with its dot, and takes up the Angle tool on the first. Undo brings the text back.

## Try the letters

Open [`examples/satin-path-letters.svg`](../examples/satin-path-letters.svg): a tapered **I**, curved **C**, **L** with a virtual division, **S** with changing directions, and **R** with a hole, three divisions, and seven directions. The R's sewing direction keeps its regions in one thread. The paths are independent of installed fonts. [`examples/satin-path.svg`](../examples/satin-path.svg) is a smaller elbow example. [`examples/satin-path-wide.svg`](../examples/satin-path-wide.svg) is an irregular 30 × 60 mm area for trying turning rows and direction edits at a larger scale.

Free direction handles stay in place during direct point edits and corner rounding. Divisions and older edge-bound directions follow the outline. Moving, rotating, mirroring, copying, and scaling a shape carry its guides with it.

In a shape with divisions, directions must advance along both sides without crossing. Virtual divisions must form a connected sequence of regions. Regions wider than 8 mm use ZigZag's turning rows and follow the authored directions.

If **Issues** reports that rows cross a gap, select the issue to see where. For a U-shaped notch, draw a virtual division from each inner corner to the nearest outside edge, across the base of each arm. Give each arm and the base a direction. The outline stays editable throughout. Until the guides work, ZigZag uses automatic satin or fill.

Reversing a path keeps its direction handles and divisions attached, including on the edges of holes. It reverses the sewing order of the regions.

The SVG attribute `data-zigzag-satin` stores guides, with free direction handles in the SVG element's coordinate system. ZigZag still reads older guides stored as edge references.
