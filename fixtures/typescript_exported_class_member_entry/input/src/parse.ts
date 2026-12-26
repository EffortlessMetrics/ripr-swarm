export interface ParsedAuth {
    username: string;
    password: string;
}

export function parseAuth(input = ''): ParsedAuth {
    const [username, password] = input.split(';');
    return { username: username ?? '', password: password ?? '' };
}
