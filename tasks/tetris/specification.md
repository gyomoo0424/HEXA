# Tetris

Create a complete, playable Tetris game that runs in a desktop web browser.

## 1. Deliverable

- Produce a single self-contained HTML file named `tetris.html`.
- Include all HTML, CSS, and JavaScript within the file.
- Do not use external libraries, frameworks, fonts, images, or network resources.
- The game must work offline by opening the HTML file directly.

## 2. Game Board

- Implement a board with 10 columns and 20 visible rows.
- Support all seven standard tetrominoes: I, O, T, S, Z, J, and L.
- Assign a distinct color to each tetromino.
- Generate pieces using a seven-bag randomization system.
- Prevent pieces from passing through walls, the floor, or previously placed blocks.

## 3. Controls

| Input       | Action                  |
| ----------- | ----------------------- |
| Left Arrow  | Move left               |
| Right Arrow | Move right              |
| Down Arrow  | Soft drop               |
| Up Arrow    | Rotate clockwise        |
| Z           | Rotate counterclockwise |
| Space       | Hard drop               |
| C           | Hold piece              |
| P           | Pause or resume         |
| R           | Restart                 |

Support basic wall kicks so that pieces can rotate near the board boundaries when sufficient space exists.

Prevent gameplay controls from scrolling the browser page.

## 4. Core Gameplay

- Pieces automatically descend at a fixed interval determined by the current level.
- Lock pieces when they can no longer descend, allowing a short lock delay.
- Detect and remove completed horizontal lines.
- Move all blocks above cleared lines downward.
- Display a ghost piece indicating the current piece's landing position.
- Display the next three upcoming pieces.
- Allow the player to hold a piece and exchange it with the current piece.
- Holding is permitted only once per active piece, until that piece is locked.
- End the game if a newly spawned piece overlaps occupied cells.

## 5. Scoring and Progression

Use the following scoring rules:

| Action            | Score                         |
| ----------------- | ----------------------------- |
| Single line clear | 100 × level                   |
| Double line clear | 300 × level                   |
| Triple line clear | 500 × level                   |
| Tetris            | 800 × level                   |
| Soft drop         | 1 per manually descended cell |
| Hard drop         | 2 per descended cell          |

- The game begins at level 1.
- Increase the level after every 10 cleared lines.
- The initial gravity interval is 1,000 milliseconds.
- Multiply the gravity interval by 0.85 for each level increase, with a minimum interval of 80 milliseconds.
- Calculate line-clear scores using the level before that line clear changes the level.

## 6. User Interface

Create a clean, modern arcade-style interface using a dark color palette.

Display the following information:

- Game title
- Main game board
- Current score
- High score
- Current level
- Total cleared lines
- Held piece
- Next three pieces
- Keyboard control guide
- Pause overlay
- Game-over overlay
- Restart button

Use browser localStorage to preserve the high score when available. The game must remain playable if localStorage is unavailable.

## 7. State Management

Ensure that gameplay and interface states remain consistent.

- The ghost piece must reflect the actual hard-drop landing position.
- The next-piece preview must reflect the actual spawning order.
- Holding and swapping pieces must preserve the correct piece types.
- Cleared lines must update the score, line counter, and level consistently.
- Gravity must use the current level.
- Pausing must stop automatic movement and gameplay input.
- Restarting must reset all temporary gameplay state while preserving the high score.
- Game over must stop gameplay until the player restarts.
- Restarting must not create duplicate game loops or input handlers.

## 8. Code Quality

Separate the game logic into clearly defined functions or classes responsible for:

- Board management
- Tetromino generation
- Collision detection
- Movement and rotation
- Piece locking
- Line clearing
- Scoring and progression
- Game state management
- Rendering
- Input handling

Avoid unnecessary complexity and duplicated logic.

## 9. Completion

Implement the actual working game rather than providing a design document, pseudocode, or explanation.

Review the implementation for functional errors and inconsistencies before submission.

Submit the completed `tetris.html` file.
