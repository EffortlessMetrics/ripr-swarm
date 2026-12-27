import { parseAuth } from './parse';

export class Url {
    auth: string;

    constructor(auth: string) {
        this.auth = auth;
    }

    get username(): string {
        return parseAuth(this.auth).username;
    }
}
